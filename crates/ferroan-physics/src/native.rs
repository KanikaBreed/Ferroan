// Copyright (c) 2026 Legion Builds
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.PhysicsModules.Jolt.Backend/JoltPhysicsBackend.cs
//   (Initialize, ShouldCollide and the layer tables, the contact-procs table
//    1284-1330, contact added 1425-1439, the continuing-contact gate
//    1628-1635, the listening switch and the contact report 1637-1679, the
//    contact record's create-time carry and removal 2157 and 2241,
//    CreateHeightFieldShape, SetTerrain, ReleaseShape 1997-2014,
//    SetWaterHeight 4604-4609, CreateBoxShape,
//    CreateBody, one Update2 of the collision slices 5150-5174,
//    SetBodyShape 2254-2267, SetBodyMotionType 2286-2301,
//    SetBodyDensity 2594-2617, MoveKinematicBody and OverlapBox 4776-4799,
//    GetBodyMass 2520-2523, ApplyForce 2800-2808, CombineMaterials and
//    PartMaterial 1447-1458 and 1564-1580, CreateCompoundShape 1792-1831,
//    SetBodyMass 2405-2425, ResolveChildUserData 2273-2284,
//    SetBodyPartMaterial 2661-2690, SetShapeDensity 2721-2745,
//    SetBodyGravityFactor 2782-2795)
//   Source/OpenSim.Region.PhysicsModules.Jolt.Backend/JoltPhysicsBackend.RayCasts.cs
//   (ClosestHits 59-153, RayCastLimited and RayCastBounded 222-341)
//   Source/OpenSim.Region.PhysicsModules.Jolt/JoltPrim.cs
//   (non-push AddForce 2185-2192, CreateBodyInternal 569-640,
//    PhysicalDensity and LoneMass 1291-1322, OwnVolume, ShapeMassFactorOf
//    and LinksetMass 1320-1352, WakeBody 1370-1374, Friction, Restitution
//    and SetContactMaterial 1382-1432, ScriptGravityFactor 1813-1820,
//    link 1993-1996, JoltShapeDensity and RebuildCompoundNow 2061-2131,
//    the Density setter 1292-1309, ApplyMass 1356-1365, WakeWhatRestsOn and
//    WakeAfterSupportMoved 1126-1140, SetMaterial 1402-1410, the GravModifier
//    setter and ApplyScriptGravity 1433-1447 and 1802-1808)
//   Source/OpenSim.Region.PhysicsModules.Jolt/JoltScene.cs
//   (Simulate and SimulateSubsteps, contact gather 3135-3154,
//    distinct pairs 3295-3309, DrainPendingActivation 2752-2760,
//    DrainDirtyLinksets 2768-2783, the camera ray's ConsumerID 2440-2445,
//    SupportWakeMargin and WakePrimsAround 3434-3465,
//    SetTerrain 3552-3615 and SetWaterLevel 3691-3695)
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4.
// This port remains available under MPL-2.0 and forms part of Ferroan's
// MIT-licensed work.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors.
// SPDX-License-Identifier: MPL-2.0

//! The Jolt bind: one physics system, and the region scene the drop steps.
//!
//! Pin9's backend calls `Foundation.Init(false)` and then builds a
//! `PhysicsSystem` from three layer tables (`JoltPhysicsBackend.cs`). Precision
//! here is the same single-precision native: the `double-precision` feature is
//! not enabled. [`PhysicsSystem`] is the smallest system joltc can create.
//! [`RegionScene`] is the harness drop and the harness rays: the region layer
//! matrix, one padded heightfield that a live `SetTerrain` swap replaces, the
//! water height, the analytic prims, `Update2`, `RayCast`,
//! `RayCastAll` and `RayCastLimited`. [`FlagWorld`] is the same ten-layer matrix, used by the
//! create-time body step. [`shapes`] is the backend's shape table and its
//! five cook methods (P3.3e).
//!
//! joltc keeps one contact-procs table for the whole process. This module
//! installs it once, in [`new_contact_listener`], which is the only place a
//! contact listener is created. Every listener's user data is a
//! [`ContactSink`], and the callbacks match on its variant before they use it.

// The region helpers are `unsafe fn` because every statement in them is a
// native call. Each call site that enters them is one `unsafe` block whose
// `SAFETY` comment covers that whole call.
#![allow(unsafe_op_in_unsafe_fn)]

mod ellipsoid;
mod shapes;

pub use shapes::{CompoundChild, ShapeId, ShapeStore};

use std::cell::Cell;
use std::error::Error;
use std::fmt;
use std::marker::PhantomData;
use std::os::raw::c_void;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicPtr, AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, Once, OnceLock, PoisonError, RwLock};

use oxijolt_sys::{
    JPH_Activation_DontActivate, JPH_BackFaceMode_IgnoreBackFaces, JPH_Body, JPH_Body_GetFriction,
    JPH_Body_GetID, JPH_Body_GetMotionProperties, JPH_Body_GetPointVelocity,
    JPH_Body_GetRestitution, JPH_Body_GetWorldSpaceSurfaceNormal, JPH_Body_IsDynamic,
    JPH_BodyCreationSettings_Create3, JPH_BodyCreationSettings_Destroy,
    JPH_BodyCreationSettings_SetAllowDynamicOrKinematic,
    JPH_BodyCreationSettings_SetAngularDamping, JPH_BodyCreationSettings_SetAngularVelocity,
    JPH_BodyCreationSettings_SetFriction, JPH_BodyCreationSettings_SetGravityFactor,
    JPH_BodyCreationSettings_SetIsSensor, JPH_BodyCreationSettings_SetLinearDamping,
    JPH_BodyCreationSettings_SetLinearVelocity, JPH_BodyCreationSettings_SetMassPropertiesOverride,
    JPH_BodyCreationSettings_SetMaxAngularVelocity, JPH_BodyCreationSettings_SetMaxLinearVelocity,
    JPH_BodyCreationSettings_SetOverrideMassProperties, JPH_BodyCreationSettings_SetRestitution,
    JPH_BodyCreationSettings_SetUserData, JPH_BodyID, JPH_BodyInterface,
    JPH_BodyInterface_ActivateBody, JPH_BodyInterface_CreateAndAddBody,
    JPH_BodyInterface_DeactivateBody, JPH_BodyInterface_GetAngularVelocity,
    JPH_BodyInterface_GetGravityFactor, JPH_BodyInterface_GetLinearVelocity,
    JPH_BodyInterface_GetMotionType, JPH_BodyInterface_GetPosition, JPH_BodyInterface_GetRotation,
    JPH_BodyInterface_GetShape, JPH_BodyInterface_GetUserData, JPH_BodyInterface_IsActive,
    JPH_BodyInterface_IsSensor, JPH_BodyInterface_RemoveAndDestroyBody,
    JPH_BodyInterface_SetAngularVelocity, JPH_BodyInterface_SetFriction,
    JPH_BodyInterface_SetGravityFactor, JPH_BodyInterface_SetIsSensor,
    JPH_BodyInterface_SetLinearVelocity, JPH_BodyInterface_SetMotionQuality,
    JPH_BodyInterface_SetMotionType, JPH_BodyInterface_SetObjectLayer,
    JPH_BodyInterface_SetRestitution, JPH_BodyInterface_SetRotation, JPH_BodyInterface_SetShape,
    JPH_BodyLockInterface_LockRead, JPH_BodyLockInterface_LockWrite,
    JPH_BodyLockInterface_UnlockRead, JPH_BodyLockInterface_UnlockWrite, JPH_BodyLockRead,
    JPH_BodyLockWrite, JPH_BoxShape_Create, JPH_BroadPhaseLayer,
    JPH_BroadPhaseLayerInterface_Destroy, JPH_BroadPhaseLayerInterfaceTable_Create,
    JPH_BroadPhaseLayerInterfaceTable_MapObjectToBroadPhaseLayer,
    JPH_CollisionCollectorType_AllHitSorted, JPH_CollisionEstimationResult,
    JPH_CollisionEstimationResult_FreeMembers, JPH_ContactListener, JPH_ContactListener_Create,
    JPH_ContactListener_Destroy, JPH_ContactListener_Procs, JPH_ContactListener_SetProcs,
    JPH_ContactManifold, JPH_ContactManifold_GetPenetrationDepth,
    JPH_ContactManifold_GetPointCount, JPH_ContactManifold_GetSubShapeID1,
    JPH_ContactManifold_GetSubShapeID2, JPH_ContactManifold_GetWorldSpaceContactPointOn1,
    JPH_ContactManifold_GetWorldSpaceContactPointOn2, JPH_ContactManifold_GetWorldSpaceNormal,
    JPH_ContactSettings, JPH_CylinderShapeSettings_Create, JPH_CylinderShapeSettings_CreateShape,
    JPH_EstimateCollisionResponse, JPH_HeightFieldShapeSettings_Create,
    JPH_HeightFieldShapeSettings_CreateShape, JPH_Init, JPH_JobSystem, JPH_JobSystem_Destroy,
    JPH_JobSystemThreadPool_Create, JPH_MassProperties, JPH_Mat4,
    JPH_MotionProperties_GetInverseMassUnchecked, JPH_MotionProperties_GetLinearDamping,
    JPH_MotionQuality_Discrete, JPH_MotionType_Dynamic, JPH_MotionType_Kinematic,
    JPH_MotionType_Static, JPH_NarrowPhaseQuery_CastRay, JPH_NarrowPhaseQuery_CastRay2,
    JPH_NarrowPhaseQuery_CastRay3, JPH_ObjectLayer, JPH_ObjectLayerFilter_Create,
    JPH_ObjectLayerFilter_Destroy, JPH_ObjectLayerFilter_Procs, JPH_ObjectLayerFilter_SetProcs,
    JPH_ObjectLayerPairFilter_Destroy, JPH_ObjectLayerPairFilterTable_Create,
    JPH_ObjectLayerPairFilterTable_EnableCollision, JPH_ObjectVsBroadPhaseLayerFilter_Destroy,
    JPH_ObjectVsBroadPhaseLayerFilterTable_Create, JPH_OverrideMassProperties_CalculateInertia,
    JPH_PhysicsSettings, JPH_PhysicsStepListener, JPH_PhysicsStepListener_Create,
    JPH_PhysicsStepListener_Destroy, JPH_PhysicsStepListener_Procs,
    JPH_PhysicsStepListener_SetProcs, JPH_PhysicsStepListenerContext, JPH_PhysicsSystem,
    JPH_PhysicsSystem_AddStepListener, JPH_PhysicsSystem_Create, JPH_PhysicsSystem_Destroy,
    JPH_PhysicsSystem_GetBodyInterface, JPH_PhysicsSystem_GetBodyInterfaceNoLock,
    JPH_PhysicsSystem_GetBodyLockInterface, JPH_PhysicsSystem_GetNarrowPhaseQuery,
    JPH_PhysicsSystem_GetPhysicsSettings, JPH_PhysicsSystem_RemoveStepListener,
    JPH_PhysicsSystem_SetContactListener, JPH_PhysicsSystem_SetGravity,
    JPH_PhysicsSystem_SetPhysicsSettings, JPH_PhysicsSystem_Update2, JPH_PhysicsSystemSettings,
    JPH_PhysicsUpdateError_None, JPH_Quat, JPH_RayCastResult, JPH_RayCastSettings,
    JPH_RotatedTranslatedShapeSettings_Create2, JPH_RotatedTranslatedShapeSettings_CreateShape,
    JPH_Shape, JPH_Shape_Destroy, JPH_Shape_GetCenterOfMass, JPH_Shape_GetVolume,
    JPH_ShapeSettings_Destroy, JPH_SphereShape_Create, JPH_SubShapeIDPair,
    JPH_SubShapeIDPair_GetBody1ID, JPH_SubShapeIDPair_GetBody2ID, JPH_TempAllocator,
    JPH_TempAllocator_Create, JPH_TempAllocator_Destroy, JPH_Vec3, JPH_Vec4,
    JobSystemThreadPoolConfig,
};

use crate::jolt_config::BasicForces;
use crate::materials::PrimSet;

/// Jolt Physics release linked through `oxijolt-sys` 1.6.0.
///
/// The crate stamps [`JOLT_COMMIT`] from that release and does not export the
/// version number. `build.rs` of `oxijolt-sys` 1.6.0 names this string as the
/// release of that commit.
pub const JOLT_VERSION: &str = "5.6.0";

/// Full Jolt commit the native library is built from.
pub const JOLT_COMMIT: &str = oxijolt_sys::JOLT_COMMIT;

/// Full joltc commit the native library is built from.
pub const JOLTC_COMMIT: &str = oxijolt_sys::JOLTC_COMMIT;

/// Revision of the `joltc_ext` sources compiled into that library.
pub const JOLTC_EXT_REVISION: &str = oxijolt_sys::JOLTC_EXT_REVISION;

/// The linked native is single precision, cross-platform deterministic, and
/// built without Jolt's asserts. A feature change fails this crate at compile
/// time.
const _: () = {
    assert!(oxijolt_sys::CROSS_PLATFORM_DETERMINISTIC_ENABLED);
    assert!(!oxijolt_sys::ASSERTS_ENABLED);
    assert!(std::mem::size_of::<oxijolt_sys::Real>() == std::mem::size_of::<f32>());
};

/// One object layer and one broad-phase layer. Enough to construct a system.
/// The region's matrix is a later row. The mapped indices are the only ones
/// those counts allow.
const OBJECT_LAYERS: u32 = 1;
const BROAD_PHASE_LAYERS: u32 = 1;
const OBJECT_LAYER: u32 = 0;
const BROAD_PHASE_LAYER: u8 = 0;

/// Capacities passed to `JPH_PhysicsSystem_Create`. Zero would select joltc's
/// own defaults. These are the bind's smoke values, not the region's caps.
const MAX_BODIES: u32 = 1024;
const MAX_BODY_PAIRS: u32 = 1024;
const MAX_CONTACT_CONSTRAINTS: u32 = 1024;

/// `JPH_PhysicsSystem_Create` or `JPH_Init` failed, a layer table did, the
/// caller is not the physics thread, or the request was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeError {
    /// `JPH_Init` returned false.
    Init,
    /// A layer table allocator returned null.
    Layers,
    /// `JPH_PhysicsSystem_Create` returned null.
    System,
    /// The caller is not the physics thread. Only that thread calls Jolt.
    OffThread,
    /// The physics thread did not run the create. The refusal says why.
    Refused(crate::thread::Refusal),
    /// A shape cook returned no native shape.
    Cook,
    /// A shape create was refused before the native call: the points,
    /// indices, children or handles are not what the backend accepts. C#
    /// throws `ArgumentException` for the same refusals.
    Invalid,
    /// `CreateAndAddBody` returned the invalid body id.
    Body,
    /// The heightfield or the box was refused before a native call.
    Bounds,
    /// The shape table is at its slot cap: a 24-bit handle cannot name
    /// another slot. Nothing was stored; every existing handle stays valid.
    ShapeTable,
}

impl fmt::Display for NativeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Init => f.write_str("JPH_Init failed"),
            Self::Layers => f.write_str("Jolt layer table creation failed"),
            Self::System => f.write_str("Jolt physics system creation failed"),
            Self::OffThread => f.write_str("Jolt was called off the physics thread"),
            Self::Refused(refusal) => write!(f, "physics system create was refused: {refusal}"),
            Self::Cook => f.write_str("Jolt shape cook returned no shape"),
            Self::Invalid => {
                f.write_str("shape create was refused: the input is not what the backend accepts")
            }
            Self::Body => f.write_str("Jolt returned no body"),
            Self::Bounds => f.write_str("heightfield or box was outside the region bounds"),
            Self::ShapeTable => {
                f.write_str("the shape table is full: a 24-bit handle cannot name another slot")
            }
        }
    }
}

impl Error for NativeError {}

/// One Jolt physics system.
///
/// Dropping the value destroys the native system and the three layer tables
/// joltc stored inside it. The value is not `Send` because it holds a raw
/// pointer. Create and destroy take a process-local lock, because joltc's
/// system map is unsynchronised.
pub struct PhysicsSystem {
    system: *mut JPH_PhysicsSystem,
}

impl PhysicsSystem {
    /// Creates one physics system.
    ///
    /// `JPH_Init` runs once per process. This function does not call
    /// `JPH_Shutdown`. A later drop destroys this system only.
    pub fn new() -> Result<Self, NativeError> {
        if !crate::thread::on_physics_thread() {
            return Err(NativeError::OffThread);
        }
        ensure_foundation()?;
        let _guard = system_lock();
        Ok(Self {
            system: create_system()?,
        })
    }
}

impl Drop for PhysicsSystem {
    fn drop(&mut self) {
        let _guard = system_lock();
        // SAFETY:
        // Ownership: `system` is the pointer `JPH_PhysicsSystem_Create` returned
        // to this value, and this is the one destroy. That call also deletes the
        // three layer tables it took ownership of.
        // Lifetime: the pointer is not used again after this call. No other
        // value holds it.
        // Threading: `system_lock` is held, so the unsynchronised system map is
        // not written by another create or destroy.
        // Bounds: the call takes that one pointer. It does not index a layer
        // or a body.
        unsafe {
            JPH_PhysicsSystem_Destroy(self.system);
        }
    }
}

/// Calls `JPH_Init` once. A false result stays false: joltc's init flag is a
/// plain bool, and a second call is not a retry.
fn ensure_foundation() -> Result<(), NativeError> {
    static INIT: OnceLock<bool> = OnceLock::new();
    let initialized = *INIT.get_or_init(|| {
        // SAFETY:
        // Ownership: `JPH_Init` takes no pointer. This process does not call
        // `JPH_Shutdown`; the foundation stays up so a later system can be
        // created without racing the init flag.
        // Lifetime: no pointer is passed or returned.
        // Threading: `OnceLock` runs this once, and `PhysicsSystem::new` calls
        // it before taking `system_lock`, so init does not overlap a system
        // create on another thread.
        // Bounds: no buffer and no layer index.
        unsafe { JPH_Init() }
    });
    if initialized {
        Ok(())
    } else {
        Err(NativeError::Init)
    }
}

/// Serialises `JPH_PhysicsSystem_Create` and `JPH_PhysicsSystem_Destroy`.
fn system_lock() -> MutexGuard<'static, ()> {
    static SYSTEMS: Mutex<()> = Mutex::new(());
    SYSTEMS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Builds the three layer tables and one physics system.
///
/// The caller holds [`system_lock`] and has already initialised Jolt.
fn create_system() -> Result<*mut JPH_PhysicsSystem, NativeError> {
    // SAFETY:
    // Ownership: each `*_Create` returns one heap object this block owns.
    // `JPH_PhysicsSystem_Create` copies the three pointers into the system and
    // `JPH_PhysicsSystem_Destroy` deletes them. If a create returns null, this
    // block deletes the objects it still owns and does not hand them over.
    // Lifetime: `settings` is a local. Create copies the pointers out of it
    // before it returns. The returned system pointer is the only one kept.
    // Threading: the caller holds `system_lock` and has called `JPH_Init`, so
    // the unsynchronised system map is not written concurrently.
    // Bounds: the tables are created with one object layer and one broad-phase
    // layer. The only map call uses object layer 0 and broad-phase layer 0,
    // both inside those counts. The three capacities are the non-zero constants
    // above. joltc passes `numBodyMutexes` 0 through to Jolt, and
    // `BodyManager::Init` auto-detects `2 * hardware_concurrency`, rounds that
    // up to a power of two, and caps it at 64.
    unsafe {
        let pair = JPH_ObjectLayerPairFilterTable_Create(OBJECT_LAYERS);
        if pair.is_null() {
            return Err(NativeError::Layers);
        }
        let broad = JPH_BroadPhaseLayerInterfaceTable_Create(OBJECT_LAYERS, BROAD_PHASE_LAYERS);
        if broad.is_null() {
            JPH_ObjectLayerPairFilter_Destroy(pair);
            return Err(NativeError::Layers);
        }
        JPH_BroadPhaseLayerInterfaceTable_MapObjectToBroadPhaseLayer(
            broad,
            OBJECT_LAYER,
            BROAD_PHASE_LAYER,
        );
        let versus = JPH_ObjectVsBroadPhaseLayerFilterTable_Create(
            broad,
            BROAD_PHASE_LAYERS,
            pair,
            OBJECT_LAYERS,
        );
        if versus.is_null() {
            JPH_BroadPhaseLayerInterface_Destroy(broad);
            JPH_ObjectLayerPairFilter_Destroy(pair);
            return Err(NativeError::Layers);
        }
        let settings = JPH_PhysicsSystemSettings {
            maxBodies: MAX_BODIES,
            numBodyMutexes: 0,
            maxBodyPairs: MAX_BODY_PAIRS,
            maxContactConstraints: MAX_CONTACT_CONSTRAINTS,
            _padding: 0,
            broadPhaseLayerInterface: broad,
            objectLayerPairFilter: pair,
            objectVsBroadPhaseLayerFilter: versus,
        };
        let system = JPH_PhysicsSystem_Create(&settings);
        if system.is_null() {
            JPH_ObjectVsBroadPhaseLayerFilter_Destroy(versus);
            JPH_BroadPhaseLayerInterface_Destroy(broad);
            JPH_ObjectLayerPairFilter_Destroy(pair);
            return Err(NativeError::System);
        }
        Ok(system)
    }
}

/// A body id joltc did not assign.
pub(crate) const INVALID_BODY: u32 = u32::MAX;

/// Object layers in `PhysicsLayer` order (`IPhysicsBackend.cs`). Ten members at Pin9.
const REGION_LAYERS: u32 = 10;
/// `BroadPhase.Count`.
const REGION_BROAD: u32 = 3;
const LAYER_TERRAIN: u32 = 0;
const LAYER_STATIC: u32 = 1;
const LAYER_DYNAMIC: u32 = 2;
const LAYER_AVATAR: u32 = 3;
const LAYER_SENSOR: u32 = 4;
const LAYER_DEBRIS: u32 = 5;
/// `PhysicsLayer.AvatarQuery`.
const LAYER_QUERY: u32 = 6;
const LAYER_PHANTOM: u32 = 7;
const LAYER_MOVING_STATIC: u32 = 8;
const LAYER_PARKED: u32 = 9;
const BROAD_NON_MOVING: u8 = 0;
const BROAD_MOVING: u8 = 1;
const BROAD_SENSOR: u8 = 2;

/// `ToBackendSettings` for a 256 m region when `[Jolt] MaxBodies` is 0.
const REGION_MAX_BODIES: u32 = 65_536;
const REGION_MAX_BODY_PAIRS: u32 = 65_536;
const REGION_MAX_CONTACT_CONSTRAINTS: u32 = 16_384;
/// `PhysicsScratchBytes`.
const SCRATCH_BYTES: u32 = 8 * 1024 * 1024;
/// `JoltMaxJobs` and `JoltMaxBarriers`.
const JOB_MAX: u32 = 2048;
const JOB_BARRIERS: u32 = 8;

/// Shipped `[Jolt]` values the drop's config records. The region's gravity
/// comes from [`SceneSettings`]; this one is the tests' shipped value.
#[cfg(test)]
const GRAVITY_Z: f32 = -9.80665;
const VELOCITY_STEPS: u32 = 20;
const POSITION_STEPS: u32 = 2;
const SPECULATIVE_CONTACT_M: f32 = 0.02;
const SLEEP_VELOCITY: f32 = 0.03;
const TERRAIN_FRICTION: f32 = 0.4;
const TERRAIN_RESTITUTION: f32 = 0.05;
const BOX_FRICTION: f32 = 0.6;
const BOX_RESTITUTION: f32 = 0.5;
/// `JoltPrim.MaxFriction` (`JoltPrim.cs` 75), via [`crate::materials`].
const PRIM_MAX_FRICTION: f32 = crate::materials::MAX_FRICTION;
/// `JoltPrim.JoltShapeDensity`: Jolt's default convex shape density, which a
/// welded linkset's part densities are relative to (`JoltPrim.cs` 2061).
const JOLT_SHAPE_DENSITY: f32 = 1000.0;
/// `JoltPrim.OwnDensityMargin` (`JoltPrim.cs` 381): under this much difference
/// between what a concave prim weighs and its cells' volume, its place in a
/// linkset's compound is the same to the eye as with the shared shape's
/// default density, so it may share that shape.
const OWN_DENSITY_MARGIN: f32 = 0.02;
const LINEAR_DAMPING: f32 = 0.02;
const ANGULAR_DAMPING: f32 = 0.05;
const MAX_LINEAR_SPEED: f32 = 500.0;
const DENSITY_SCALE: f32 = 0.01;
const SIM_DENSITY: f32 = 1000.0;
const MIN_DYNAMIC_MASS: f32 = 1.0e-3;
/// `JoltPrim.MinDensity` and `MaxDensity` (`JoltPrim.cs` 78–79), via
/// [`crate::materials`].
const PRIM_MIN_DENSITY: f32 = crate::materials::MIN_DENSITY;
const PRIM_MAX_DENSITY: f32 = crate::materials::MAX_DENSITY;
/// `JoltPrim.MinGravityModifier` and `MaxGravityModifier` (`JoltPrim.cs`
/// 76–77), via [`crate::materials`].
const PRIM_MIN_GRAVITY_MODIFIER: f32 = crate::materials::MIN_GRAVITY_MODIFIER;
const PRIM_MAX_GRAVITY_MODIFIER: f32 = crate::materials::MAX_GRAVITY_MODIFIER;
/// `BodyDesc.Default.Density` (`IPhysicsBackend.cs` 299).
const BODY_DEFAULT_DENSITY: f32 = 1000.0;
/// The density an own-mass reading takes for a part the region scene holds
/// without dynamics. Core hands every actor the part's `Density`, whose
/// default is 1000 simulator units, and the actor scales it by 0.01
/// (`JoltPrim.cs` 1291–1311), so a part with no dynamics of its own reads the
/// scaled default. A finite density in `PrimDynamics` goes through
/// [`PrimDynamics::physical_density`] instead.
const DEFAULT_PART_DENSITY: f32 = BODY_DEFAULT_DENSITY * DENSITY_SCALE;
/// An unturned prim: `Quaternion.Identity`, and the axis correction a box,
/// sphere or mesh part is cooked with.
const IDENTITY_ROTATION: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
/// `JoltConfig.MaxPhysicsStepRate`.
const MAX_PHYSICS_STEP_RATE: f32 = 1000.0;
const DEFAULT_CONVEX_RADIUS: f32 = 0.05;
/// `QueryFilter` (`IPhysicsBackend.cs`). `Default` is the analytic cast's mask.
const QUERY_TERRAIN: u32 = 1 << 0;
const QUERY_STATIC: u32 = 1 << 1;
const QUERY_DYNAMIC: u32 = 1 << 2;
const QUERY_AVATAR: u32 = 1 << 3;
const QUERY_SENSOR: u32 = 1 << 4;
#[cfg(test)]
const QUERY_DEFAULT: u32 = QUERY_TERRAIN | QUERY_STATIC | QUERY_DYNAMIC | QUERY_AVATAR;
/// `CoincidentEpsilonSq`. Same body and this distance squared collapse to one hit.
const COINCIDENT_EPSILON_SQ: f32 = 1.0e-6;
/// A shorter direction, or a non-positive distance, is no hit.
const MIN_RAY_DIRECTION: f32 = 1.0e-12;
/// Maximum requested output span. Coincident raw hits do not consume a slot.
pub(crate) const RAY_COLLECT_CAP: usize = 256;
const MIN_VELOCITY_FOR_RESTITUTION: f32 = 1.0;
#[cfg(test)]
const HEARTBEAT_HZ: f64 = 11.0;
pub(crate) const REGION_METRES: usize = 256;

/// The region settings the stepped scene is created with.
///
/// Pin9 `JoltConfig.ToBackendSettings` (`JoltConfig.cs` 419, 424): gravity is
/// `[Jolt] Gravity` along Z, and the body table is `[Jolt] MaxBodies`, or the
/// 256 m area default when that is 0. The backend sets the gravity on the
/// system and reads the same value in its contact law (`JoltPhysicsBackend.cs`
/// 1007, 1499).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SceneSettings {
    pub(crate) gravity_z: f32,
    /// At least 1: the terrain's slot.
    pub(crate) max_bodies: u32,
    /// `[Jolt] TwoSidedMeshCollision`: a triangle mesh adds each triangle's
    /// reverse (`JoltPhysicsBackend.cs` 1775–1777, `JoltConfig.cs` 439).
    pub(crate) two_sided_meshes: bool,
    /// `[Jolt] BasicForcesBehaviour` (`JoltConfig.cs` 814–818), which
    /// `JoltPrim.MaterialTableFor` (`JoltPrim.cs` 113–114) selects the
    /// preset table with. InWorldz is the default.
    pub(crate) basic_forces: BasicForces,
}

impl SceneSettings {
    /// The shipped `[Jolt]` defaults for a 256 m region.
    #[cfg(test)]
    pub(crate) const SHIPPED: Self = Self {
        gravity_z: GRAVITY_Z,
        max_bodies: REGION_MAX_BODIES,
        two_sided_meshes: false,
        basic_forces: BasicForces::InWorldz,
    };

    /// `gravity_z` must be finite. A `max_bodies` of 0 is the area default,
    /// as `ToBackendSettings` reads it.
    pub(crate) fn new(gravity_z: f32, max_bodies: i32) -> Result<Self, NativeError> {
        if !gravity_z.is_finite() {
            return Err(NativeError::Bounds);
        }
        let max_bodies = if max_bodies <= 0 {
            REGION_MAX_BODIES
        } else {
            u32::try_from(max_bodies).map_err(|_| NativeError::Bounds)?
        };
        Ok(Self {
            gravity_z,
            max_bodies,
            two_sided_meshes: false,
            basic_forces: BasicForces::InWorldz,
        })
    }

    /// The same settings with `TwoSidedMeshCollision` as given.
    pub(crate) fn with_two_sided_meshes(self, two_sided_meshes: bool) -> Self {
        Self {
            two_sided_meshes,
            ..self
        }
    }

    /// The same settings with `[Jolt] BasicForcesBehaviour` as given.
    pub(crate) fn with_basic_forces(self, basic_forces: BasicForces) -> Self {
        Self {
            basic_forces,
            ..self
        }
    }

    /// Box slots: the table less the one the terrain holds.
    fn box_slots(&self) -> u32 {
        self.max_bodies.saturating_sub(1)
    }
}

/// `HandleTable<T>` without its items (`JoltPhysicsBackend.cs` 5404–5451).
/// A handle is the slot in the low 24 bits and the slot's generation in the
/// high 8. Generation 0 is never issued. A removed slot's generation goes up
/// by one, 255 wrapping to 1, and the slot joins the back of the free queue,
/// which `add` takes from before it opens a new slot. The scene's body cap
/// bounds the slots in use, so the free queue and the high-water mark are
/// bounded too.
#[derive(Debug, Default)]
struct HandleSlots {
    /// Per slot: its generation and whether a body holds it.
    generations: Vec<(u8, bool)>,
    free: std::collections::VecDeque<u32>,
}

impl HandleSlots {
    const INDEX_BITS: u32 = 24;
    const INDEX_MASK: u32 = (1 << Self::INDEX_BITS) - 1;

    /// `HandleTable.Add`.
    fn add(&mut self) -> u32 {
        let slot = match self.free.pop_front() {
            Some(slot) => slot,
            None => {
                self.generations.push((0, false));
                (self.generations.len() - 1) as u32 & Self::INDEX_MASK
            }
        };
        let (generation, live) = &mut self.generations[slot as usize];
        *live = true;
        if *generation == 0 {
            *generation = 1;
        }
        (u32::from(*generation) << Self::INDEX_BITS) | slot
    }

    /// `HandleTable.Remove`. A handle that is not live does nothing.
    fn remove(&mut self, handle: u32) -> bool {
        let slot = handle & Self::INDEX_MASK;
        let generation = (handle >> Self::INDEX_BITS) as u8;
        let Some((held, live)) = self.generations.get_mut(slot as usize) else {
            return false;
        };
        if generation == 0 || *held != generation || !*live {
            return false;
        }
        *live = false;
        *held = if *held == 255 { 1 } else { *held + 1 };
        self.free.push_back(slot);
        true
    }
}

/// A restored prim's body and the shape only it uses. A welded linkset's
/// entry is its root's: its body holds `compound`, which holds `shape` and
/// each child's shape.
struct HeldPrim {
    id: JPH_BodyID,
    /// The part's own cooked shape (`_shape`).
    shape: *mut JPH_Shape,
    /// The part's axis correction (`_axisCorrection`), which turns a body's
    /// rotation into the prim's: a cylinder's is the axis it was cooked with,
    /// every other part's the identity. The actor keeps it whether or not the
    /// part has a body, so the readout needs it for a static part too, whose
    /// `weld` is `None`.
    axis: [f32; 4],
    /// The welded compound the body holds (`_compoundShape`), or null.
    compound: *mut JPH_Shape,
    /// `JoltBodyRecord.Mass`, the mass `GetBodyMass` returns: what the body
    /// was created with, the `LinksetMass` a rebuild wrote over it, the
    /// `LoneMass` a re-cook of a lone part wrote over it, or the mass a
    /// toggle's new body was created with (`JoltPhysicsBackend.cs`
    /// 2113–2123, 2150–2158, 2405–2425 and 2610). Zero for a body that is not
    /// dynamic, and for a part that has none.
    body_mass: f32,
    /// The welded children in link order (`_linkChildren`). Each left
    /// `prims` when it was welded and has no body of its own.
    children: Vec<WeldedChild>,
    /// A dynamic body created asleep and woken at the top of the next
    /// `advance` (`RegisterPendingActivation`, `JoltPrim.cs` 632–640).
    pending: bool,
    /// What a weld reads from a dynamic part's actor. `None` for a static or
    /// kinematic part.
    weld: Option<WeldPart>,
    /// The actor's `_velocity` and `_rotationalVelocity` as the last dynamic
    /// phase left them (`JoltPrim.cs` 573–574, 717–721, 1571–1605): what
    /// `CreateBodyInternal` hands to the next body a recreate makes, and what
    /// the readout answers for a part whose body never moves and never drains.
    /// Placement and a delink start it at the zero the body is born with; the
    /// spin setter writes it whatever the part's kind; the toggle to
    /// non-physical writes it from the body it removes.
    motion: RetainedMotion,
    /// The group root this part links to (`ScenePrim::link_root`).
    link_root: u32,
    /// The descriptor the part was placed with. `RecreateBody` re-cooks from
    /// the part's own shape, flags and material (`JoltPrim.cs` 1196–1221),
    /// so the toggle reads them back from here; the body's density and
    /// gravity come from the actor, and the toggle leaves this descriptor's
    /// `dynamics` mirroring the actor's stored fields.
    prim: ScenePrim,
    /// How the current shape was cooked and the facts the actor keeps from it.
    cook: CookFacts,
    /// The actor's stored material and gravity fields, which the live setters
    /// read and write (`JoltPrim.cs` 1292–1309, 1382–1400 and 1436–1447).
    actor: ActorFields,
    /// Where the part sits, which `WakeWhatRestsOn` queries around
    /// (`JoltPrim.cs` 1129–1137). Only a non-physical part reads it; the
    /// toggles that leave a part keep the box current, rewriting its center
    /// and rotation from the carried pose, so the box is the live pose when
    /// a static part's material setter reads it.
    place: PlacedBox,
}

/// The motion the actor keeps between bodies: the pin's `_velocity` and
/// `_rotationalVelocity` fields, which the drain leaves behind (`JoltPrim.cs`
/// 717–721), the setters write whatever the part's kind (1571–1605), and
/// `CreateBodyInternal` hands to the next body it makes (573–574). A static
/// body is never drained, so this is what survives a part's static phase: the
/// motion of the body the toggle to non-physical removed, which `toggle-cells`
/// 's static2 phase lines record (`C0635D6E` while the static body reads
/// zero).
#[derive(Clone, Copy, Debug)]
struct RetainedMotion {
    /// `_velocity`.
    velocity: [f32; 3],
    /// `_rotationalVelocity`.
    angular: [f32; 3],
}

impl Default for RetainedMotion {
    fn default() -> Self {
        Self {
            velocity: [0.0; 3],
            angular: [0.0; 3],
        }
    }
}

/// The cook facts a part's actor keeps: `_shapeKind`'s side, `HullCount`,
/// `_massVolume` and `_massFactor` (`JoltPrim.cs` 409–424, 266 and 369). The
/// actor holds them whether the part has a body of its own or is a sub-shape
/// of its root's compound, so the scene holds them either way and a `delink`
/// gives the part back with them.
#[derive(Clone, Copy, Debug, PartialEq)]
struct CookFacts {
    kind: PrimCookKind,
    hulls: u32,
    mass_volume: Option<f64>,
    mass_factor: f32,
}

/// The `JoltPrim` fields a live setter stores and re-reads: the actor's
/// managed state beside the body (`JoltPrim.cs` 66–73, 1292–1309,
/// 1382–1400 and 1436–1447).
#[derive(Clone, Copy, Debug)]
struct ActorFields {
    /// `_friction`: the part's value the create stored, wood by default.
    friction: f32,
    /// `_restitution`.
    restitution: f32,
    /// `_simDensity`, in simulator units. `0` is "never set": the getter then
    /// reads `BodyDesc.Default.Density` (`JoltPrim.cs` 1294). A refused
    /// non-finite set leaves it (`JoltPrim.cs` 1297).
    sim_density: f32,
    /// `_gravityModifier`, 1 until a set changes it.
    gravity_modifier: f32,
    /// `_buoyancy`, 0 until a set changes it.
    buoyancy: f32,
}

impl ActorFields {
    /// `PhysicalDensity` (`JoltPrim.cs` 1311): the stored density times the
    /// scale, or `BodyDesc.Default.Density` when none is stored.
    fn physical_density(&self) -> f32 {
        if self.sim_density > 0.0 {
            self.sim_density * DENSITY_SCALE
        } else {
            BODY_DEFAULT_DENSITY
        }
    }
}

/// Where a part sits, the box `WakeWhatRestsOn` grows and queries
/// (`JoltPrim.cs` 1129–1137, `JoltScene.cs` 3440–3465).
#[derive(Clone, Copy, Debug)]
struct PlacedBox {
    /// `_position`.
    center: [f32; 3],
    /// `_size * 0.5`.
    half: [f32; 3],
    /// `_orientation`.
    rotation: [f32; 4],
}

/// A welded child: its own shape, which the root's compound also holds,
/// its actor's fields, and its place on the object (`_linkOffset` and
/// `_linkRotation`, `JoltPrim.cs` 1508–1510, set by `LinkOffsetOf`
/// 1540–1546 when it is first welded).
struct WeldedChild {
    local: u32,
    shape: *mut JPH_Shape,
    part: WeldPart,
    /// The descriptor the part was placed with, which a `delink` gives its
    /// entry back so a later toggle re-cooks from the part and not from the
    /// compound (`RecreateBody`'s own path, `JoltPrim.cs` 1210–1221).
    prim: ScenePrim,
    /// The part's own cook facts, which its entry kept until it was welded.
    cook: CookFacts,
    /// The child actor's stored fields (`JoltPrim` of the child), which its
    /// own setters read and write.
    actor: ActorFields,
    place: PlacedBox,
    offset: [f32; 3],
    relative: [f32; 4],
}

/// A root a link or a delink marked since the last drain, with the children
/// it welds now. `LinkChild` only records the membership and marks the root
/// (`JoltPrim.cs` 2028–2042), and `DrainDirtyLinksets` rebuilds each marked
/// root once at the top of the next simulate (`JoltScene.cs` 2743–2746 and
/// 2768–2783).
struct DirtyLink {
    root: u32,
    /// The children `LinkChild` added since this root was first marked, in
    /// that order. Empty for a mark that welds nothing: a `delink` or an
    /// `UnlinkChild`, whose rebuild releases the compound.
    weld: Vec<u32>,
}

/// The fields of a physical part's `JoltPrim` that `RebuildCompoundNow`
/// and `CreateBodyInternal` read (`JoltPrim.cs` 569–640, 2070–2131).
#[derive(Clone, Copy, Debug)]
struct WeldPart {
    /// `_position`.
    position: [f32; 3],
    /// `_orientation`, the prim rotation.
    prim_rotation: [f32; 4],
    /// `_axisCorrection`: a cylinder's turn onto Jolt's Y axis, else identity.
    axis: [f32; 4],
    /// The correction the current body pose was created with: what
    /// `CreateBodyInternal` (572) and `RebuildCompoundNow` (2096) baked into
    /// the body's rotation when it was made. The rebuild unwraps the old body
    /// into the prim rotation with *this* copy — the pin's `_orientation` is
    /// still the value the previous drain wrote, with the correction that was
    /// in effect then, and a re-cook that changed the correction has replaced
    /// `axis` with the one the new body will carry. A part with no body of its
    /// own keeps the value from when it was placed; a delink sets it to the
    /// correction its new body is created with.
    body_axis: [f32; 4],
    /// `BodyOrientationOf(_orientation)`.
    body_rotation: [f32; 4],
    /// `_velocity` and `_rotationalVelocity`, which `CreateBodyInternal`
    /// gives a new body (`JoltPrim.cs` 573–574).
    linear: [f32; 3],
    angular: [f32; 3],
    /// `PhysicalDensity`.
    density: f32,
    /// `_massVolume` (`JoltPrim.cs` 369), the `double` the actor keeps,
    /// 0 when the cook gave none.
    mass_volume: f64,
    /// `_pbs`'s shape fields and `_size`, for the one re-cook that reads them:
    /// `MakeShapePrivate` (389–397) re-cooks a part that may not share its
    /// shape through `CookOwnShape` (409–427), which cooks from the profile at
    /// the part's own size. `None` for an analytic part, whose shape is not a
    /// profile cook and never takes that re-cook.
    profile: Option<ProfilePrim>,
    /// Whether the part's shape is a scaled record over the unit cells
    /// compound, which is a shape registered in its own right
    /// (`ScaledFromBase`, `JoltScene.cs` 1512–1531, registers the scaled record
    /// over the basis the cook already registered). The live shape count is
    /// those registrations, so such a part costs two. False for every other
    /// cook, and for an analytic part: only a cells cook scales, and a cells
    /// cook is a physical part's, which always has a `WeldPart`.
    scaled_base: bool,
    /// `_friction` and `_restitution`.
    friction: f32,
    restitution: f32,
    /// `ScriptGravityFactor`.
    gravity_factor: f32,
    /// `BodyLayer`.
    layer: JPH_ObjectLayer,
    /// `_isVolumeDetect`.
    sensor: bool,
}

/// One welded linkset body: the compound's child user data in sub-shape
/// order and each child's material (`JoltShapeRecord.CompoundChildUserData`
/// and `CompoundIndexBits`, `JoltBodyRecord.PartFriction` and
/// `PartRestitution`; `JoltPhysicsBackend.cs` 1792–1831 and 2661–2690).
#[derive(Clone, Debug)]
struct CompoundParts {
    /// The smallest `b` with `1 << b` at least the child count.
    bits: u32,
    users: Vec<u32>,
    materials: Vec<(f32, f32)>,
}

impl CompoundParts {
    /// The child index a sub-shape id carries in its low bits.
    fn index(&self, sub_shape: u32) -> Option<usize> {
        let mask = if self.bits >= 32 {
            u32::MAX
        } else {
            (1u32 << self.bits) - 1
        };
        let index = (sub_shape & mask) as usize;
        (index < self.users.len()).then_some(index)
    }
}

/// A box kept beside the drop's single body.
struct HeldBody {
    id: JPH_BodyID,
    dynamic: bool,
    activated: bool,
    /// `JoltBodyRecord.Mass`, the mass `GetBodyMass` returns. Zero on a static box.
    #[cfg(test)]
    mass: f32,
}

/// One narrow-phase hit. `user_data` is the body user data.
/// `child_user_data` is the struck child's on a welded linkset and 0 on any
/// other body (`ResolveChildUserData`, `JoltPhysicsBackend.cs` 2273–2284).
#[derive(Clone, Copy, Debug, Default)]
pub struct SceneRayHit {
    pub body: u32,
    pub user_data: u64,
    pub child_user_data: u32,
    /// The hit's `SubShapeID2`.
    pub sub_shape: u32,
    pub point: [f32; 3],
    pub normal: [f32; 3],
    pub distance: f32,
}

/// Box, sphere, or cylinder, the three analytic prims `CookPrimShape` builds
/// before a hull or a mesh.
#[derive(Clone, Copy, Debug)]
pub enum AnalyticKind {
    Box,
    Sphere,
    Cylinder,
}

/// How `CookPrimShape` builds a restored part (`JoltScene.cs` 1217–1290).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ScenePrimShape {
    /// The uncut box, sphere or cylinder fast path, from
    /// [`crate::analytic_shape`].
    Analytic(crate::AnalyticShape),
    /// A part made from its own profile and path that the fast path does
    /// not take: the mesher's extrusion, cooked by the part's physics state.
    Profile(ProfilePrim),
    /// The bounding box, `size / 2`. A mesh or sculpt part's shape is its
    /// asset's, which the region scene does not hold, so `CookPrimShape`
    /// gives it this box until the asset is cooked.
    Bounds {
        /// Half the part's size.
        half: [f32; 3],
    },
}

/// The shape fields `Meshmerizer.ExtrudePrimShape` reads, and the size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProfilePrim {
    /// `ProfileBegin`.
    pub profile_begin: u16,
    /// `ProfileEnd`.
    pub profile_end: u16,
    /// `PathBegin`.
    pub path_begin: u16,
    /// `PathEnd`.
    pub path_end: u16,
    /// `ProfileCurve`: `HollowShape` in the high nibble.
    pub profile_curve: u8,
    /// `PathCurve`.
    pub path_curve: u8,
    /// `ProfileHollow`.
    pub profile_hollow: u16,
    /// `PathScaleX`.
    pub path_scale_x: u8,
    /// `PathScaleY`.
    pub path_scale_y: u8,
    /// `PathShearX`.
    pub path_shear_x: u8,
    /// `PathShearY`.
    pub path_shear_y: u8,
    /// `PathTwist`.
    pub path_twist: i8,
    /// `PathTwistBegin`.
    pub path_twist_begin: i8,
    /// `PathTaperX`.
    pub path_taper_x: i8,
    /// `PathTaperY`.
    pub path_taper_y: i8,
    /// `PathSkew`.
    pub path_skew: i8,
    /// `PathRadiusOffset`.
    pub path_radius_offset: i8,
    /// `PathRevolutions`.
    pub path_revolutions: u8,
    /// The part's size, in metres.
    pub size: [f32; 3],
}

/// One restored prim in the region scene: `AddPrimShape` for a part that
/// `ApplyPhysics` gives an actor (`JoltScene.cs` 1150–1183). Its user data
/// is `local`, the part's local id, so a query hit names the part.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScenePrim {
    /// The part's scene local id.
    pub local: u32,
    /// What `CookPrimShape` builds.
    pub shape: ScenePrimShape,
    /// `AbsolutePosition`.
    pub position: [f32; 3],
    /// `GetWorldRotation()`, XYZW. A cylinder's axis correction is applied
    /// here, before this rotation (`JoltPrim.cs` 237).
    pub rotation: [f32; 4],
    /// `VolumeDetectActive`: the `Sensor` layer, which wins over phantom
    /// (`JoltPrim.cs` 241–245), and a sensor body.
    pub sensor: bool,
    /// `STATUS_PHANTOM` on a physical group: the `Phantom` layer.
    pub phantom: bool,
    /// The group is physical: the `Dynamic` layer, and a hull or cells for a
    /// mesher shape. Without `dynamics` the body is kinematic and holds the
    /// pose the frame gives it.
    pub physical: bool,
    /// `PRIM_PHYSICS_SHAPE_CONVEX`: one hull for a mesher shape.
    pub convex: bool,
    /// A dynamic body the scene steps (`JoltPrim.cs` 581–602): set for
    /// every part of a physical group. A lone part is its own body. The parts
    /// of a linkset that share `link_root` are welded into one compound body
    /// (`RebuildCompoundNow`, `JoltPrim.cs` 2070–2131).
    pub dynamics: Option<PrimDynamics>,
    /// The local id of the part's group root (`link`, `JoltPrim.cs`
    /// 1993–1996). The root's own prim has `link_root == local`.
    pub link_root: u32,
    /// `SceneObjectPart.Friction`, which `AddToPhysics` hands the actor
    /// after its material (`SceneObjectPart.cs` 5070–5075).
    pub friction: f32,
    /// `SceneObjectPart.Restitution`, handed over the same way.
    pub restitution: f32,
}

impl ScenePrim {
    /// The actor's `_friction` and `_restitution` after the `Friction` and
    /// `Restitution` setters (`JoltPrim.cs` 1382–1400): clamped to 0..=255
    /// and 0..=1. A non-finite value is refused and leaves the material's,
    /// which for a part's own value is wood's, the part's default
    /// (`SceneObjectPart.cs` 410–411): the part's setters refuse what the
    /// actor's would (2024–2065).
    fn material(&self) -> (f32, f32) {
        actor_material(self.friction, self.restitution)
    }
}

/// See [`ScenePrim::material`].
fn actor_material(friction: f32, restitution: f32) -> (f32, f32) {
    let friction = if friction.is_finite() {
        friction.clamp(0.0, PRIM_MAX_FRICTION)
    } else {
        BOX_FRICTION
    };
    let restitution = if restitution.is_finite() {
        restitution.clamp(0.0, 1.0)
    } else {
        BOX_RESTITUTION
    };
    (friction, restitution)
}

/// What a physical part's dynamic body reads from its part: the values
/// `AddToPhysics` hands the actor (`SceneObjectPart.cs` 5072–5076).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PrimDynamics {
    /// `SceneObjectPart.Density`, in simulator units (default 1000).
    pub density: f32,
    /// `SceneObjectPart.GravityModifier`.
    pub gravity_modifier: f32,
    /// `SceneObjectPart.Buoyancy`, after the actor's setter. The body feels
    /// `(1 - buoyancy)` of the region's gravity.
    pub buoyancy: f32,
}

impl PrimDynamics {
    /// `JoltPrim.PhysicalDensity` after the `Density` setter (`JoltPrim.cs`
    /// 1291–1311): the density clamped to 1..=22587 and scaled by 0.01. A
    /// non-finite density is refused and leaves the body at `BodyDesc`'s
    /// default 1000.
    fn physical_density(&self) -> f32 {
        if self.density.is_finite() {
            self.density.clamp(PRIM_MIN_DENSITY, PRIM_MAX_DENSITY) * DENSITY_SCALE
        } else {
            BODY_DEFAULT_DENSITY
        }
    }

    /// `JoltPrim.ScriptGravityFactor` (`JoltPrim.cs` 1813–1820) with the
    /// modifier after its setter (1436–1447, clamped to −1..=28; a
    /// non-finite one is refused and stays 1) and a non-finite buoyancy
    /// refused (1784–1797, it stays 0).
    fn gravity_factor(&self, gravity_z: f32) -> f32 {
        let modifier = if self.gravity_modifier.is_finite() {
            self.gravity_modifier
                .clamp(PRIM_MIN_GRAVITY_MODIFIER, PRIM_MAX_GRAVITY_MODIFIER)
        } else {
            1.0
        };
        let buoyancy = if self.buoyancy.is_finite() {
            self.buoyancy
        } else {
            0.0
        };
        crate::gravity::script_gravity_factor(
            buoyancy,
            modifier,
            crate::gravity::GravityScale {
                max_linear: MAX_LINEAR_SPEED,
                step_rate: MAX_PHYSICS_STEP_RATE,
                gravity_length: gravity_z.abs(),
            },
        )
    }
}

/// One pose the body interface returns after a heartbeat.
#[derive(Clone, Copy, Debug)]
pub struct SceneBodyState {
    pub active: bool,
    pub position: [f32; 3],
    pub velocity: [f32; 3],
    pub angular: [f32; 3],
    pub rotation: [f32; 4],
}

/// One placed part's state for the recording replay, read beside the body
/// the part's actor names. See [`RegionScene::prim_read`].
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PrimRead {
    /// `IsBodyAwake` of that body.
    pub active: bool,
    /// The mass the backend holds (`JoltBodyRecord.Mass`'s counterpart).
    /// `None` for a welded child, which has no body record of its own.
    pub mass: Option<f32>,
    /// The gravity factor the body last reads.
    pub gravity_factor: f32,
    /// The stored `_friction` and `_restitution`.
    pub friction: f32,
    pub restitution: f32,
    /// The stored `_simDensity` and `_gravityModifier`.
    pub sim_density: f32,
    pub gravity_modifier: f32,
    /// The stored `_buoyancy`.
    pub buoyancy: f32,
    /// The part's entry in the root's part-material table, for a welded
    /// linkset's part; `None` for a lone body, whose material is the body's.
    pub part: Option<(f32, f32)>,
}

/// What a placed prim's cook produced, the test read-out
/// [`RegionScene::prim_cook`] returns: the Rust-side mirror of the
/// recorder's reads off the live part — `GetShapeVolume` and `GetBodyMass`
/// (`JoltPhysicsBackend.cs` 2520–2523, 2693–2701) and `JoltPrim.ShapeKind`
/// and `HullCount` (`JoltPrim.cs` 178, 264–267). The kind is the joltc
/// shape subtype: `hull(mesher)` is the one convex hull,
/// `JPH_ShapeSubType_ConvexHull`, and the cells compound is a compound
/// subtype whose count `hulls` carries.
#[cfg(test)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct PrimCook {
    /// The cooked shape's volume, `JPH_Shape_GetVolume`.
    pub volume: f32,
    /// The mass the dynamic body was created with; the zero a static or
    /// kinematic part was created with.
    pub mass: f32,
    /// The joltc subtype of the part's own cooked shape
    /// (`JPH_Shape_GetSubType`), what Ferroan actually built.
    pub sub_type: oxijolt_sys::JPH_ShapeSubType,
    /// How many convex hulls the shape is made of, `HullCount`'s law
    /// (`JoltPrim.cs` 264–267): the compound's sub-shape count for a
    /// compound, else one — `_hullCount`'s initial value, which every
    /// non-cells, non-hull-list cook leaves.
    pub hulls: u32,
}

/// One part of the region scene as its `JoltPrim` reads it (`JoltPrim.cs`
/// 1046–1075, 1228–1237, 1453–1502 and 1569–1605): the pose, velocity and
/// spin the engine's cache holds, the part's own mass and the mass its body's
/// record holds, and the centre of mass a script reads.
///
/// A welded child has no body of its own. Its pose is the one its root carries
/// it to (`SyncFromLink`, 1521–1537), its centre of mass is that pose turned
/// by its own shape's, and its cached velocity is the one it held when it was
/// welded, which no drain updates and a `delink` overwrites (2010–2011).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScenePrimState {
    /// `BodyHandle.IsValid`: the part has a body of its own.
    pub body: bool,
    /// `IsWeldedChild`: the part is a sub-shape of its root's compound.
    pub welded: bool,
    /// `_position`, in region coordinates.
    pub position: [f32; 3],
    /// `_orientation`, XYZW: the prim rotation, a cylinder's axis correction
    /// removed as the drain does (693).
    pub rotation: [f32; 4],
    /// `_velocity` and `_rotationalVelocity`, the getters at 1571–1573 and
    /// 1594–1596: for a welded child the cache the weld took from its body,
    /// which no drain updates; see the type's note.
    pub velocity: [f32; 3],
    pub angular: [f32; 3],
    /// `Mass`: the mass the body's record holds for a lone dynamic part, the
    /// part's own (`OwnMass`, 1250–1285) for every other part.
    pub mass: f32,
    /// `BodyMass` (`GetBodyMass`, `JoltPhysicsBackend.cs` 2518–2523): the mass
    /// the backend's record holds. Zero for a part with no body.
    pub body_mass: f32,
    /// `CenterOfMass`: the whole linkset's mass-weighted centre for a compound
    /// root (`LinksetCenterOfMass`, 1469–1481), the part's own otherwise.
    pub center_of_mass: [f32; 3],
}

/// The two live counts `Run.Capacity` reports
/// (`JoltPhysicsBackend.cs` 4995–4996): `_system.BodiesCount` and the shape
/// handle table's live count. The physics cost of a linkset is its shape
/// count: the compound is one more registered shape than its parts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SceneCounts {
    /// Terrain, the restored prims and the stock boxes.
    pub bodies: usize,
    /// Every registered shape: the terrain wrapper, each part's own, each
    /// welded child's, and each compound.
    pub shapes: usize,
}

/// How `CookPrimShape` (`JoltScene.cs` 1217–1290) built a placed part's
/// shape. The recording reads the same facts as `_shapeKind`'s label, the
/// hull count and the weight; this is the side's own vocabulary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrimCookKind {
    /// The uncut box, sphere or cylinder fast path, or a bounding box a
    /// mesher cook fell back to.
    Analytic,
    /// A non-physical part's triangle mesh, `mesh(mesher)`.
    Mesh,
    /// One convex hull, `hull(mesher)`.
    Hull,
    /// A physical PRIM part's compound of convex cells, `hulls(prim xN)`.
    Cells,
}

/// What one placed part's body reports: its handle, layer, motion, sensor bit
/// and pose, beside the cook facts its entry stores.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PrimBodyState {
    /// The scene handle of the body (`BodyHandle`), 0 when none.
    pub handle: u32,
    /// The object layer, one of the crate's `LAYER_*` values.
    pub layer: u32,
    /// The Jolt motion type value: 0 static, 1 kinematic, 2 dynamic.
    pub motion: u32,
    /// The backend sensor bit (`IsSensor`).
    pub sensor: bool,
    /// The body is awake (`IsActive`).
    pub active: bool,
    /// World position.
    pub position: [f32; 3],
    /// Linear velocity.
    pub velocity: [f32; 3],
    /// Angular velocity.
    pub angular: [f32; 3],
    /// Body orientation, `(x, y, z, w)`.
    pub rotation: [f32; 4],
    /// How the shape was cooked.
    pub kind: PrimCookKind,
    /// `HullCount` (`JoltPrim.cs` 266): the winning candidate's cell
    /// count for a cells cook, else 1.
    pub hulls: u32,
    /// `_massVolume` (`JoltPrim.cs` 369) as `f64` bits; 0 when the cook gave
    /// no weight.
    pub mass_volume_bits: u64,
    /// `_massFactor` (`ShapeMassFactorOf`, `JoltPrim.cs` 1339–1343) as
    /// `f32` bits.
    pub mass_factor_bits: u32,
}

/// What a physical toggle read from the old body and wrote into the new
/// body's descriptor: `RecreateBody` keeps the transform and the velocity
/// (`JoltPrim.cs` 1196–1221, `CreateBodyInternal` 569–574). The pose is the
/// old body's; the motion is keyed on the old body's motion type, not the
/// flag: a dynamic body's own reads are the cache the drain leaves written
/// from it (`ApplyStepState` 678–727, the write at 717–721), and a static or
/// kinematic one — which the drain never writes (the kinematic skip at
/// 681–682) — leaves it to the retained `_velocity` and
/// `_rotationalVelocity`, a static phase holding the removed body's motion.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CarriedPose {
    /// The old body's position.
    pub position: [f32; 3],
    /// The linear velocity the new body is created with: the old body's own
    /// reads when it is dynamic, the retained motion when it is static or
    /// kinematic.
    pub velocity: [f32; 3],
    /// The angular velocity the new body is created with, from the same two
    /// sources as [`CarriedPose::velocity`].
    pub angular: [f32; 3],
    /// The old body's rotation, `(x, y, z, w)`.
    pub rotation: [f32; 4],
}

/// `JoltPrim.IsPhysical`'s answer for one placed part.
///
/// `applied` is false when the part is not placed, its physical flag already
/// holds the value asked for, it is a welded part whose root's compound is
/// P3.12b, or a root or a child whose weld the next drain has not run yet —
/// the toggle writes the `weld` the rebuild reads, and one taken in that
/// window would lose the queued weld for good; then nothing changed and both
/// fields below are `None`. A part whose new body the backend refuses is an
/// `Err` and not a `PrimToggle`: the scene drops the entry, as the weld sync
/// does for a failed compound rebuild, where Pin9 leaves a bodyless prim.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PrimToggle {
    /// The recreate ran and the part's new body is in the scene.
    pub applied: bool,
    /// The new body's state, or `None` when the toggle was not applied.
    pub state: Option<PrimBodyState>,
    /// What the recreate carried — the old body's pose and the motion the new
    /// body is created with (see [`CarriedPose`]) — or `None` when the toggle
    /// was not applied.
    pub carried: Option<CarriedPose>,
}

/// Frozen contact-law numbers the step listener reads, plus the scene's
/// contact-report state.
///
/// Each field is stored before the listener is published, except the step
/// length, which the physics thread stores before `Update2` and the job
/// threads load during that update. The wants table and the report ring are
/// the Q392 additions: the physics thread writes the wants table outside
/// `Update2` and the job workers read it inside the callbacks; the workers
/// push reports and the physics thread drains them between updates.
struct ContactLaw {
    bodies_no_lock: AtomicPtr<JPH_BodyInterface>,
    gravity_z: AtomicU32,
    penetration_slop: AtomicU32,
    position_share: AtomicU32,
    step_seconds: AtomicU32,
    /// Welded linkset bodies by Jolt body id. Bounded by the scene's body
    /// cap: one entry per held compound body.
    parts: RwLock<std::collections::BTreeMap<JPH_BodyID, CompoundParts>>,
    /// `JoltBodyRecord.WantsContactEvents` by Jolt body id (`PushContact`'s
    /// Persist gate and estimator switch, `JoltPhysicsBackend.cs` 1633–1639,
    /// Pin9). Bounded by the scene's body cap: one entry per held body,
    /// carried at create (`AddBody`'s record, 2157) and cleared at every
    /// destroy that retires the id (`RemoveBody`, 2241).
    wants: RwLock<std::collections::BTreeMap<u32, bool>>,
    /// The report ring the added and persisted callbacks push. At most
    /// [`CONTACT_RING_CAP`] reports between drains; the rest are counted.
    ring: Mutex<ReportRing>,
}

/// The scene's report ring: the held reports and the drops at the cap.
struct ReportRing {
    reports: Vec<StoredReport>,
    dropped: u64,
}

impl ReportRing {
    fn new() -> Self {
        Self {
            reports: Vec::new(),
            dropped: 0,
        }
    }

    /// `JoltContactListener.Push` (`JoltPhysicsBackend.cs` 5351, Pin9): a
    /// report past the cap is counted and not held.
    fn push(&mut self, report: StoredReport) {
        if self.reports.len() >= CONTACT_RING_CAP {
            self.dropped = self.dropped.saturating_add(1);
            return;
        }
        self.reports.push(report);
    }

    /// Take the ring's reports and drop count. The caller owns the buffer it
    /// gets back; the ring starts empty again and regrows as the next
    /// update's reports arrive, bounded by the cap.
    fn drain(&mut self) -> (Vec<StoredReport>, u64) {
        let reports = std::mem::take(&mut self.reports);
        let dropped = self.dropped;
        self.dropped = 0;
        (reports, dropped)
    }
}

impl ContactLaw {
    fn new(bodies_no_lock: *mut JPH_BodyInterface, gravity_z: f32, slop: f32, share: f32) -> Self {
        Self {
            bodies_no_lock: AtomicPtr::new(bodies_no_lock),
            gravity_z: AtomicU32::new(gravity_z.to_bits()),
            penetration_slop: AtomicU32::new(slop.to_bits()),
            position_share: AtomicU32::new(share.to_bits()),
            step_seconds: AtomicU32::new(0),
            parts: RwLock::new(std::collections::BTreeMap::new()),
            wants: RwLock::new(std::collections::BTreeMap::new()),
            ring: Mutex::new(ReportRing::new()),
        }
    }

    /// `SetBodyWantsContactEvents` (`JoltPhysicsBackend.cs` 2963, Pin9) and
    /// the create-time `desc.WantsContactEvents` the record copies at
    /// `AddBody` (2157): the body's flag in the record `PushContact` reads.
    /// The physics thread writes; a callback reads. The entry lives with the
    /// body: every create path carries it and every destroy that retires a
    /// body id clears it, as `RemoveBody` removes the record (2241). C#
    /// fills the value from the prim's collision-subscription count
    /// (`JoltPrim.cs` 576, 880 and 2289–2294); that mechanism is a later
    /// row, so the production create paths carry `false`, as an
    /// unsubscribed prim's record carries false in C#.
    fn set_wants(&self, body: u32, wants: bool) {
        self.wants
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(body, wants);
    }

    /// Whether one body wants contact events. An absent body does not.
    fn wants(&self, body: u32) -> bool {
        self.wants
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&body)
            .copied()
            .unwrap_or(false)
    }

    /// `RemoveBody` removes the body's record (`JoltPhysicsBackend.cs` 2241,
    /// Pin9): the entry dies with the body, so an id Jolt recycles never
    /// inherits a stale flag. The physics thread calls this at every destroy
    /// that retires an id; a callback reads.
    fn clear_wants(&self, body: u32) {
        self.wants
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&body);
    }

    /// Push one report from a callback. The ring mutex is the only shared
    /// state the callbacks take; the physics thread drains between updates.
    fn push_report(&self, report: StoredReport) {
        self.ring
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(report);
    }

    /// Take the reports and the drop count of one drain.
    fn drain_reports(&self) -> (Vec<StoredReport>, u64) {
        self.ring
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .drain()
    }

    /// Record a welded linkset body's children. The physics thread writes
    /// this outside `Update2`; the job workers read it inside.
    fn set_parts(&self, body: JPH_BodyID, parts: CompoundParts) {
        self.parts
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(body, parts);
    }

    fn clear_parts(&self, body: JPH_BodyID) {
        self.parts
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&body);
    }

    /// `SetBodyPartMaterial` on a welded body: the part's own entry. False
    /// when `body` is not welded or does not hold `local`.
    fn set_part_material(&self, body: JPH_BodyID, local: u32, material: (f32, f32)) -> bool {
        let mut parts = self.parts.write().unwrap_or_else(PoisonError::into_inner);
        let Some(found) = parts.get_mut(&body) else {
            return false;
        };
        match found.users.iter().position(|user| *user == local) {
            Some(index) => {
                found.materials[index] = material;
                true
            }
            None => false,
        }
    }

    /// `ResolveChildUserData`: the struck child's local id, or 0.
    fn child_user_data(&self, body: JPH_BodyID, sub_shape: u32) -> u32 {
        let parts = self.parts.read().unwrap_or_else(PoisonError::into_inner);
        parts
            .get(&body)
            .and_then(|found| found.index(sub_shape).map(|index| found.users[index]))
            .unwrap_or(0)
    }

    /// `PartMaterial` (`JoltPhysicsBackend.cs` 1564–1580): the struck
    /// child's own friction and restitution on a welded linkset, else
    /// `fallback`, the body's.
    fn part_material(&self, body: JPH_BodyID, sub_shape: u32, fallback: (f32, f32)) -> (f32, f32) {
        let parts = self.parts.read().unwrap_or_else(PoisonError::into_inner);
        parts
            .get(&body)
            .and_then(|found| found.index(sub_shape).map(|index| found.materials[index]))
            .unwrap_or(fallback)
    }

    /// The compound's entry for one child user data, by local id: the
    /// recording replay's counterpart of reading `JoltBodyRecord.PartFriction`
    /// at the child's index (`JoltPhysicsBackend.cs` 5507–5508). `None` when
    /// the body is not welded or does not hold the id.
    #[cfg(test)]
    fn part_entry(&self, body: JPH_BodyID, local: u32) -> Option<(f32, f32)> {
        let parts = self.parts.read().unwrap_or_else(PoisonError::into_inner);
        let found = parts.get(&body)?;
        let index = found.users.iter().position(|user| *user == local)?;
        found.materials.get(index).copied()
    }

    fn set_step_seconds(&self, seconds: f32) {
        self.step_seconds
            .store(seconds.to_bits(), Ordering::Release);
    }

    fn gravity_z(&self) -> f32 {
        f32::from_bits(self.gravity_z.load(Ordering::Acquire))
    }

    fn slop(&self) -> f32 {
        f32::from_bits(self.penetration_slop.load(Ordering::Acquire))
    }

    fn share(&self) -> f32 {
        f32::from_bits(self.position_share.load(Ordering::Acquire))
    }

    fn step_seconds(&self) -> f32 {
        f32::from_bits(self.step_seconds.load(Ordering::Acquire))
    }
}

/// One box the create-time step asks the backend to add.
pub(crate) struct BoxBody {
    /// Half extents, metres.
    pub half: [f32; 3],
    /// World position, metres.
    pub position: [f32; 3],
    /// 0 static, 1 kinematic, 2 dynamic.
    pub motion: u8,
    /// `PhysicsLayer` value.
    pub layer: u32,
    /// Volume detect. The body reports contact and does not resolve it.
    pub sensor: bool,
    /// Linear damping. Static bodies ignore it.
    pub damping: f32,
    /// Linear velocity carried onto a dynamic body. Static bodies keep it on the actor.
    pub velocity: [f32; 3],
    /// Body orientation, `(x, y, z, w)`. Identity is `(0, 0, 0, 1)`.
    pub rotation: [f32; 4],
    /// Angular velocity carried onto a dynamic body. Static bodies keep it on the actor.
    pub angular: [f32; 3],
}

/// Pose, linear and angular velocity, and whether the body is in the active set.
pub(crate) struct BodyPose {
    pub position: [f32; 3],
    pub velocity: [f32; 3],
    pub angular: [f32; 3],
    /// Body orientation, `(x, y, z, w)`.
    pub rotation: [f32; 4],
    pub active: bool,
}

/// One contact report from the step that just returned.
///
/// `Begin` is a contact Jolt added during the update. `Persist` is a contact
/// that was already touching. `End` is a contact that separated. Scoring skips
/// `End` and skips `Persist` unless a body wants events.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReportedContact {
    /// Newly added. Counted without a subscription.
    Begin { a: u32, b: u32 },
    /// Still touching. Counted only when a body wants events.
    Persist { a: u32, b: u32 },
    /// Separated. Not a score.
    End { a: u32, b: u32 },
}

/// `JoltScene._contactBufMax` before region init. Same cap as `physics.contacts`.
const CONTACT_CAP: usize = 2048;

const PHASE_BEGIN: u8 = 0;
const PHASE_PERSIST: u8 = 1;
const PHASE_END: u8 = 2;

/// The phase of a backend contact report the region scene collects.
///
/// `Begin` is what `OnContactAdded` reported and `Persist` what
/// `OnContactPersisted` reported (`JoltPhysicsBackend.cs` 1043–1044, Pin9).
/// The `End` phase is not collected by this row; it belongs to the collision
/// dispatch rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneContactPhase {
    /// Newly added. Never gated.
    Begin,
    /// Still touching. Gated on a body that wants events.
    Persist,
}

/// One backend contact report the region scene built during the update that
/// just returned.
///
/// `a` and `b` are the scene's body handles for the pair the callback received
/// as `body1` and `body2`; a body the scene no longer holds reads 0, which is
/// `BodyId.Invalid`. `point` is the point on body `a` at manifold index 0,
/// `normal` is the manifold's world-space normal (from `a` toward `b`),
/// `relative_speed` is how fast the pair parts along that normal where they
/// touch, from the point velocities the callback sees before the step's solve,
/// and `impulse` is the sum of the estimator's per-point normal impulses,
/// clamped at zero — or zero when neither body wants contact events, because
/// then the estimator is skipped (`PushContact`, `JoltPhysicsBackend.cs`
/// 1641–1679, Pin9).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SceneContactReport {
    /// The scene handle of `body1`, or 0.
    pub a: u32,
    /// The scene handle of `body2`, or 0.
    pub b: u32,
    /// Which callback reported the pair.
    pub phase: SceneContactPhase,
    /// `GetWorldSpaceContactPointOn1(0)`, or zero on an empty manifold.
    pub point: [f32; 3],
    /// `WorldSpaceNormal`.
    pub normal: [f32; 3],
    /// `Dot(v2(point2) - v1(point), normal)`, or zero on an empty manifold.
    pub relative_speed: f32,
    /// The summed per-point normal impulses, at least zero.
    pub impulse: f32,
}

/// The backend contact ring: `MaxContactConstraints * 2` reports
/// (`JoltPhysicsBackend.cs` 1060, Pin9: the listener is created with
/// `_settings.MaxContactConstraints * 2`). A report past the cap is dropped
/// and counted, as the ring's `Push` does.
const CONTACT_RING_CAP: usize = REGION_MAX_CONTACT_CONSTRAINTS as usize * 2;

/// One report held in the scene's ring. The bodies are Jolt ids; the drain
/// resolves the scene handles.
struct StoredReport {
    a: u32,
    b: u32,
    phase: u8,
    point: [f32; 3],
    normal: [f32; 3],
    relative_speed: f32,
    impulse: f32,
}

struct StoredContact {
    a: u32,
    b: u32,
    phase: u8,
}

struct ContactInner {
    reports: Vec<StoredContact>,
    dropped: u32,
    wants: std::collections::BTreeMap<u32, bool>,
}

/// Reports collected while `Update2` runs. Job workers push. The physics thread drains.
struct ContactLog {
    inner: Mutex<ContactInner>,
}

impl ContactLog {
    fn new() -> Self {
        let mut reports = Vec::new();
        reports.reserve_exact(CONTACT_CAP);
        Self {
            inner: Mutex::new(ContactInner {
                reports,
                dropped: 0,
                wants: std::collections::BTreeMap::new(),
            }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, ContactInner> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn watch(&self, id: u32, wants: bool) {
        self.lock().wants.insert(id, wants);
    }

    fn forget(&self, id: u32) {
        self.lock().wants.remove(&id);
    }

    fn push(&self, a: u32, b: u32, phase: u8) {
        let mut guard = self.lock();
        if phase == PHASE_PERSIST {
            let left = guard.wants.get(&a).copied().unwrap_or(false);
            let right = guard.wants.get(&b).copied().unwrap_or(false);
            if !left && !right {
                return;
            }
        }
        if guard.reports.len() >= CONTACT_CAP {
            guard.dropped = guard.dropped.saturating_add(1);
            return;
        }
        guard.reports.push(StoredContact { a, b, phase });
    }

    fn drain(&self) -> Vec<ReportedContact> {
        let (reports, dropped) = {
            let mut guard = self.lock();
            let reports = std::mem::take(&mut guard.reports);
            let dropped = guard.dropped;
            guard.dropped = 0;
            guard.reports.reserve_exact(CONTACT_CAP);
            (reports, dropped)
        };
        if dropped > 0 {
            let observed = (CONTACT_CAP as u64).saturating_add(u64::from(dropped));
            ferroan_diag::drop_bound(
                ferroan_diag::PHYSICS_CONTACTS,
                ferroan_diag::Kind::Hard,
                CONTACT_CAP as u64,
                observed,
                "physics.contacts",
            );
        }
        reports
            .into_iter()
            .map(|report| match report.phase {
                PHASE_PERSIST => ReportedContact::Persist {
                    a: report.a,
                    b: report.b,
                },
                PHASE_END => ReportedContact::End {
                    a: report.a,
                    b: report.b,
                },
                _ => ReportedContact::Begin {
                    a: report.a,
                    b: report.b,
                },
            })
            .collect()
    }
}

/// What a contact listener's user data points at.
///
/// joltc has one contact-procs table for the process (`ManagedContactListener::s_Procs`),
/// so every listener in this crate calls the same four procs. Each listener
/// carries its own sink, and the procs match on the variant before using it.
/// [`new_contact_listener`] is the only constructor of a listener, so the user
/// data is always a live `ContactSink`.
enum ContactSink {
    /// The drop scene's `CombineMaterials` and `BounceFromTheSurface`.
    Law(ContactLaw),
    /// The body-flags world's contact reports.
    Log(ContactLog),
}

impl ContactSink {
    fn law(&self) -> Option<&ContactLaw> {
        match self {
            Self::Law(law) => Some(law),
            Self::Log(_) => None,
        }
    }

    fn log(&self) -> Option<&ContactLog> {
        match self {
            Self::Log(log) => Some(log),
            Self::Law(_) => None,
        }
    }
}

/// The region scene the harness drop steps.
///
/// Create, cook, body and step run on the physics thread. The value is not
/// `Send`: it holds the native pointers.
pub(crate) struct RegionScene {
    system: *mut JPH_PhysicsSystem,
    bodies: *mut JPH_BodyInterface,
    temp: *mut JPH_TempAllocator,
    jobs: *mut JPH_JobSystem,
    listener: *mut JPH_ContactListener,
    /// Heap address the listener holds. Always [`ContactSink::Law`].
    sink: Box<ContactSink>,
    handles: std::collections::BTreeMap<u32, u32>,
    terrain_shape: *mut JPH_Shape,
    terrain_inner: *mut JPH_Shape,
    terrain_body: JPH_BodyID,
    /// The scene's `_terrainField` (`JoltScene.cs` 193): the padded `(N+1)`-square
    /// samples `SetTerrain` cooked, retained after the swap so `TerrainHeightAt`
    /// reads the exact field the collision surface was built from. Empty until
    /// a field is stored.
    terrain_field: Vec<f32>,
    /// The scene's `_terrainFieldM` (`JoltScene.cs` 194): the retained field's
    /// edge in samples.
    terrain_field_m: usize,
    /// The backend's `_waterHeight`: the region water plane in metres, stored by
    /// `SetWaterHeight` for buoyancy and queries. Zero until a row is stored.
    water_height: f32,
    /// The backend's `_rejectedNonFinite` (`JoltPhysicsBackend.cs` 496, moved by
    /// `CountRejectedNonFinite` 2044-2045): the non-finite water heights
    /// `SetWaterHeight` refused. The stored water stays; the counter still moves.
    rejected_non_finite: u64,
    /// Boxes added beside the drop's single box. The drop leaves this empty.
    more_shapes: Vec<*mut JPH_Shape>,
    more_bodies: Vec<HeldBody>,
    /// Restored prims by local id. Each entry owns its body and its shape.
    prims: std::collections::BTreeMap<u32, HeldPrim>,
    /// Each welded child's root, by the child's local id. One entry per
    /// child in a root's `children`.
    linked_to: std::collections::BTreeMap<u32, u32>,
    /// Roots a live setter marked dirty (`MarkLinksetDirty`, `JoltScene.cs`
    /// 2743–2746), in mark order. [`Self::advance`] drains them
    /// (`DrainDirtyLinksets`, 2768–2783) before it activates pending bodies.
    dirty_roots: Vec<u32>,
    /// The same roots for the O(1) duplicate check, as C#'s
    /// `HashSet<JoltPrim>` gives `MarkLinksetDirty`: a linear scan of the
    /// order-keeping vector would make one density batch over distinct roots
    /// quadratic on the physics thread. Drained with `dirty_roots`.
    dirty_seen: std::collections::BTreeSet<u32>,
    /// The roots a link or a delink marked since the last
    /// [`Self::drain_dirty_links`], in the order each was first marked.
    dirty_links: Vec<DirtyLink>,
    /// The body handle table the query hits report.
    slots: HandleSlots,
    settings: SceneSettings,
    deterministic: bool,
    calls: Vec<String>,
}

impl RegionScene {
    /// `Initialize` for the shipped drop: layers, broad phase, solver, damping
    /// inputs, gravity, the scratch allocator and one job pool. `settings`
    /// carries the region's `[Jolt] Gravity` and `MaxBodies`.
    pub(crate) fn new(settings: SceneSettings) -> Result<Self, NativeError> {
        if !settings.gravity_z.is_finite() || settings.max_bodies == 0 {
            return Err(NativeError::Bounds);
        }
        if !crate::thread::on_physics_thread() {
            return Err(NativeError::OffThread);
        }
        ensure_foundation()?;
        let _guard = system_lock();
        let threads = job_threads();
        // SAFETY: see `create_region`. The lock is held and Jolt is initialised.
        // The returned pointers are the ones this value owns.
        let created = unsafe { create_region(threads, settings)? };
        let mut scene = Self {
            system: created.system,
            bodies: created.bodies,
            temp: created.temp,
            jobs: created.jobs,
            listener: created.listener,
            sink: created.sink,
            handles: std::collections::BTreeMap::new(),
            terrain_shape: std::ptr::null_mut(),
            terrain_inner: std::ptr::null_mut(),
            terrain_body: INVALID_BODY,
            terrain_field: Vec::new(),
            terrain_field_m: 0,
            water_height: 0.0,
            rejected_non_finite: 0,
            more_shapes: Vec::new(),
            more_bodies: Vec::new(),
            prims: std::collections::BTreeMap::new(),
            linked_to: std::collections::BTreeMap::new(),
            dirty_roots: Vec::new(),
            dirty_seen: std::collections::BTreeSet::new(),
            dirty_links: Vec::new(),
            slots: HandleSlots::default(),
            settings,
            deterministic: created.deterministic,
            calls: Vec::new(),
        };
        let deterministic = scene.deterministic;
        scene.note(format!(
            "Initialize layers={REGION_LAYERS} broad={REGION_BROAD} \
             bodies={} pairs={REGION_MAX_BODY_PAIRS} \
             contacts={REGION_MAX_CONTACT_CONSTRAINTS} gravity={:08X} \
             velocity_steps={VELOCITY_STEPS} position_steps={POSITION_STEPS} \
             speculative={:08X} sleep={:08X} job_threads={threads} \
             deterministic={deterministic}",
            settings.max_bodies,
            settings.gravity_z.to_bits(),
            SPECULATIVE_CONTACT_M.to_bits(),
            SLEEP_VELOCITY.to_bits()
        ));
        Ok(scene)
    }

    fn note(&mut self, line: impl Into<String>) {
        if self.calls.len() < 256 {
            self.calls.push(line.into());
        }
    }

    /// `SetTerrain` for a 256 m map: pad, cook and swap the terrain body in.
    /// Pin9 `JoltScene.SetTerrain` (`JoltScene.cs` 3552-3615) with the backend's
    /// `SetTerrain` (`JoltPhysicsBackend.cs` 4542-4602): the backend removes the
    /// held terrain body before it creates the next one, and the scene releases
    /// the previous shape handle once the new body holds the new shape
    /// (`ReleaseShape` 1997-2014). A cook that fails leaves the held terrain in
    /// place, as the C# cook throws before the body swap. A body the engine
    /// refuses leaves no terrain and is reported, the previous shape pair is
    /// released either way, as Pin9 releases `_terrainShape` after the swap
    /// attempt, and the padded field is retained either way, as Pin9 stores
    /// `_terrainField` after the swap attempt; the refusal of a swap that
    /// cannot allocate is `physics.max-bodies` (P3.63). The pad is the one
    /// `pad_heightfield` stores.
    pub(crate) fn set_height_map(&mut self, samples: &[f32]) -> Result<(), NativeError> {
        let field = crate::pad_heightfield(REGION_METRES as i32, REGION_METRES as i32, samples)
            .ok_or(NativeError::Bounds)?;
        let n = REGION_METRES + 1;
        if field.len() != n * n {
            return Err(NativeError::Bounds);
        }
        let _guard = system_lock();
        // SAFETY:
        // Ownership: `field` is the padded square `SetTerrain` cooks, and
        // `cook_heightfield` returns its wrapper and inner shapes with one owner
        // ref each. A held terrain body and its two shapes are removed and
        // destroyed here once the new body is created; the new shapes are stored
        // on this scene until the next swap or `Drop`. On a failed cook nothing
        // is touched; on a refused body both new shapes are destroyed here, and
        // the previous pair is released as well because its body is already
        // removed, as the C# scene releases the previous shape after the swap
        // attempt either way.
        // Lifetime: the old body is removed before its shapes are destroyed, so
        // no step or query reaches either afterwards.
        // Threading: the physics thread holds `system_lock`, so no `Update2`,
        // create or destroy runs during the call, as the backend's lock does.
        // Bounds: `n` is 257, which is >= 3 and matches the buffer length; the
        // copies stay inside that buffer. The calls take those pointers and one
        // body id from this system. They do not index a layer.
        unsafe {
            let (wrapper, inner) = cook_heightfield(&field, n)?;
            let old_body = std::mem::replace(&mut self.terrain_body, INVALID_BODY);
            let old_shape = std::mem::replace(&mut self.terrain_shape, std::ptr::null_mut());
            let old_inner = std::mem::replace(&mut self.terrain_inner, std::ptr::null_mut());
            // The backend's `SetTerrain`: remove the held terrain body, then
            // create the new one with DontActivate. The released handle's slot
            // goes to the new body at the next generation, as the handle table
            // reuses it.
            if old_body != INVALID_BODY {
                JPH_BodyInterface_RemoveAndDestroyBody(self.bodies, old_body);
                self.release_handle(old_body);
            }
            match add_static_body(
                self.bodies,
                wrapper,
                JPH_Vec3 {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                },
                TERRAIN_FRICTION,
                TERRAIN_RESTITUTION,
                LAYER_TERRAIN,
            ) {
                Ok(id) => {
                    // The old handle is released after the body swap, as
                    // `JoltScene.SetTerrain` releases `_terrainShape` once
                    // `backend.SetTerrain` replaced its body.
                    if !old_shape.is_null() {
                        JPH_Shape_Destroy(old_shape);
                    }
                    if !old_inner.is_null() {
                        JPH_Shape_Destroy(old_inner);
                    }
                    self.terrain_body = id;
                    self.terrain_shape = wrapper;
                    self.terrain_inner = inner;
                    self.register_handle(id);
                    // Retain the cooked samples for `TerrainHeightAt`, as
                    // `JoltScene.SetTerrain` retains `_terrainField` after the
                    // swap (`JoltScene.cs` 3592-3595): the exact field the
                    // collision surface was built from, so heights agree with
                    // contacts.
                    self.terrain_field = field;
                    self.terrain_field_m = n;
                }
                Err(error) => {
                    // The refused attempt still retained the padded field, as
                    // `JoltScene.SetTerrain` stores `_terrainField` and
                    // `_terrainFieldM` after the body attempt and before it
                    // releases the previous shape (`JoltScene.cs` 3587-3595):
                    // the backend's refusal flags `TerrainBodyMissing` and
                    // returns without throwing (`JoltPhysicsBackend.cs`
                    // 4573-4582), so `TerrainHeightAt` reads the refused map.
                    // C# holds the new shape until the next swap; that is not
                    // observable, and destroying it here is fine.
                    self.terrain_field = field;
                    self.terrain_field_m = n;
                    JPH_Shape_Destroy(wrapper);
                    JPH_Shape_Destroy(inner);
                    // The refused attempt still released the previous pair, as
                    // `JoltScene.SetTerrain` releases `_terrainShape` after the
                    // backend's swap attempt either way (`JoltScene.cs` 3596-3600):
                    // the old body is removed above, so the old wrapper and inner
                    // shape have no holder left and `Drop` cannot reach them.
                    if !old_shape.is_null() {
                        JPH_Shape_Destroy(old_shape);
                    }
                    if !old_inner.is_null() {
                        JPH_Shape_Destroy(old_inner);
                    }
                    return Err(error);
                }
            }
        }
        self.carry_wants(self.terrain_body);
        let turn = quarter_turn_x();
        self.note(format!(
            "SetTerrain n={n} friction={:08X} restitution={:08X} body={:08X} \
             quat={:08X},{:08X},{:08X},{:08X}",
            TERRAIN_FRICTION.to_bits(),
            TERRAIN_RESTITUTION.to_bits(),
            self.terrain_body,
            turn.x.to_bits(),
            turn.y.to_bits(),
            turn.z.to_bits(),
            turn.w.to_bits()
        ));
        Ok(())
    }

    /// The backend's `SetWaterHeight` (`JoltPhysicsBackend.cs` 4604-4609): the
    /// region water plane in metres, stored for buoyancy and queries. A non-finite
    /// height is refused and the stored value stays, as C# counts the refusal and
    /// returns. The scene-level `SetWaterLevel` (`JoltScene.cs` 3691-3695) stores
    /// `WaterLevel` before the backend call; that copy is the frame's water height.
    pub(crate) fn set_water_height(&mut self, height: f32) -> Result<(), NativeError> {
        if !height.is_finite() {
            // C# counts the refusal before it returns and keeps the stored
            // height (`JoltPhysicsBackend.cs` 4604-4609, `CountRejectedNonFinite`
            // 2044-2045). The counter is the recording's `RejectedNonFinite`.
            self.rejected_non_finite = self.rejected_non_finite.saturating_add(1);
            return Err(NativeError::Bounds);
        }
        self.water_height = height;
        Ok(())
    }

    /// The stored `_waterHeight`: the water plane in metres.
    pub(crate) fn water_height(&self) -> f32 {
        self.water_height
    }

    /// The backend's `_rejectedNonFinite`: the non-finite water heights this
    /// scene refused and counted. The swap replay reads it on the running
    /// scene beside the retained water.
    #[cfg(test)]
    pub(crate) fn rejected_non_finite(&self) -> u64 {
        self.rejected_non_finite
    }

    /// The retained padded field: the samples `SetTerrain` cooked into the
    /// collision surface, the scene's `_terrainField` (`JoltScene.cs` 193).
    /// Empty until a field is stored. The swap replay reads it back from the
    /// scene instead of rebuilding it from the input.
    #[cfg(test)]
    pub(crate) fn terrain_field(&self) -> &[f32] {
        &self.terrain_field
    }

    /// `TerrainHeightAt` (`JoltScene.cs` 195-210): the bilinear terrain height
    /// at region XY from the retained padded field — the same samples the
    /// collision heightfield was cooked from (1 m spacing, origin at the region
    /// corner). Clamps outside the field; a scene with no field reads 0, and so
    /// does a non-finite coordinate.
    pub(crate) fn terrain_height_at(&self, x: f32, y: f32) -> f32 {
        let m = self.terrain_field_m;
        if self.terrain_field.is_empty() || m < 2 {
            return 0.0;
        }
        if !x.is_finite() || !y.is_finite() {
            return 0.0;
        }
        // C# clamps to `m - 1.001f`, so the truncated coordinate keeps both
        // neighbour samples of the bilinear inside the edge.
        let limit = m as f32 - 1.001;
        let x = x.clamp(0.0, limit);
        let y = y.clamp(0.0, limit);
        let x0 = x as usize;
        let y0 = y as usize;
        let fx = x - x0 as f32;
        let fy = y - y0 as f32;
        let h00 = self.terrain_field[y0 * m + x0];
        let h10 = self.terrain_field[y0 * m + x0 + 1];
        let h01 = self.terrain_field[(y0 + 1) * m + x0];
        let h11 = self.terrain_field[(y0 + 1) * m + x0 + 1];
        h00 * (1.0 - fx) * (1.0 - fy)
            + h10 * fx * (1.0 - fy)
            + h01 * (1.0 - fx) * fy
            + h11 * fx * fy
    }

    pub(crate) fn advance(
        &mut self,
        steps: i32,
        dt: f32,
        collision_steps: i32,
    ) -> Result<(), NativeError> {
        self.drain_dirty_linksets();
        self.activate_more();
        for _ in 0..steps {
            self.update(dt, collision_steps)?;
        }
        Ok(())
    }

    /// `DrainDirtyLinksets` (`JoltScene.cs` 2768–2783): rebuild each root a
    /// live setter marked, in mark order, at the top of the simulate and
    /// before the pending activations. A root that left the scene is dropped.
    fn drain_dirty_linksets(&mut self) {
        if self.dirty_roots.is_empty() {
            return;
        }
        let roots = std::mem::take(&mut self.dirty_roots);
        self.dirty_seen.clear();
        for root in roots {
            self.rebuild(root, &[]);
        }
    }

    fn update(&mut self, delta_time: f32, collision_steps: i32) -> Result<(), NativeError> {
        if let Some(law) = self.sink.law() {
            law.set_step_seconds(delta_time / collision_steps.max(1) as f32);
        }
        let _guard = system_lock();
        // SAFETY: `system`, `temp` and `jobs` are the pointers `new` stored.
        // `collision_steps` is 6 or the `CollisionStepsAt` result, at least 1.
        // The physics thread holds the lock, so create and destroy do not run.
        // The contact procs read this scene's `ContactSink::Law` through the
        // listener user data and do not re-enter this lock.
        let error = unsafe {
            JPH_PhysicsSystem_Update2(
                self.system,
                delta_time,
                collision_steps,
                self.temp,
                self.jobs,
            )
        };
        self.note(format!(
            "Update2 dt={:08X} collision_steps={collision_steps} error={error}",
            delta_time.to_bits()
        ));
        if error == 0 {
            Ok(())
        } else {
            Err(NativeError::System)
        }
    }

    /// Refuses a box or prim past the configured table. Pin9 counts terrain
    /// as a body and `CreateAndAddBody` refuses past `MaxBodies`
    /// (`JoltPhysicsBackend.cs` 2131-2138). The terrain slot is held whether
    /// or not `SetTerrain` has run yet.
    fn held_bodies(&self) -> usize {
        self.more_bodies.len() + self.prims.len()
    }

    fn admit_body(&self) -> Result<(), NativeError> {
        let slots = self.settings.box_slots();
        if self.held_bodies() >= slots as usize {
            ferroan_diag::refuse(
                ferroan_diag::PHYSICS_SCENE_BODIES,
                ferroan_diag::Kind::Hard,
                u64::from(slots),
                self.held_bodies() as u64 + 1,
                "physics.scene",
            );
            return Err(NativeError::Bounds);
        }
        Ok(())
    }

    /// Refuses a material-setter batch past the scene's box slots before any
    /// setter runs. Every entry of the batch APIs does native work — a
    /// non-physical part's entry runs the `WakeWhatRestsOn` collide query
    /// (`JoltScene.cs` 3439–3465) — and a batch larger than the table could
    /// never have all of its entries find their prim, so the scene's own
    /// capacity is the admission bound. `physics.material-batch`.
    pub(crate) fn admit_batch(&self, entries: usize) -> Result<(), NativeError> {
        let slots = self.settings.box_slots();
        if entries > slots as usize {
            ferroan_diag::refuse(
                ferroan_diag::PHYSICS_MATERIAL_BATCH,
                ferroan_diag::Kind::Hard,
                u64::from(slots),
                entries as u64,
                "physics.scene",
            );
            return Err(NativeError::Bounds);
        }
        Ok(())
    }

    /// Remove the restored prims in `remove`, then place each of `place`.
    /// A local already placed is replaced. A prim with a non-finite pose or
    /// size is skipped. Placement stops at the first prim past
    /// `physics.scene-bodies`, which is reported once. Returns how many of
    /// `place` are in the scene.
    pub(crate) fn sync_prims(&mut self, remove: &[u32], place: &[ScenePrim]) -> usize {
        // Roots that `link` or `UnlinkChild` marked, in the order they were
        // first marked (`MarkLinksetDirty`, `JoltScene.cs` 2743–2746).
        let mut dirty: Vec<u32> = Vec::new();
        for local in remove {
            self.remove_prim(*local, &mut dirty);
        }
        let mut placed = 0;
        for prim in place {
            self.remove_prim(prim.local, &mut dirty);
            if self.admit_body().is_err() {
                break;
            }
            if self.place_prim(prim).is_ok() {
                placed += 1;
                // `SceneObjectPart.AddToPhysics` links a physical child's new
                // actor to its root's (`SceneObjectPart.cs` 5123–5133).
                let root = prim.link_root;
                if prim.dynamics.is_some()
                    && root != prim.local
                    && self
                        .prims
                        .get(&root)
                        .is_some_and(|held| held.weld.is_some())
                    && !dirty.contains(&root)
                {
                    dirty.push(root);
                }
            }
        }
        // `link` only records the membership and marks the root dirty
        // (`LinkChild`, `JoltPrim.cs` 2028–2042). The weld waits for
        // `DrainDirtyLinksets` at the top of the next simulate, before it
        // casts or steps (`JoltScene.cs` 2768–2783 and 2802–2803), which
        // [`Self::drain_dirty_links`] runs on the heartbeat: a part placed
        // here as a child of a welded root is still a part with its own body
        // until then.
        self.mark_dirty_links(&dirty, place);
        placed
    }

    /// The roots `dirty` names, in the order they were first marked, each
    /// marked for the next drain with the parts `place` lists as newly linked
    /// to it (`MarkLinksetDirty`, `JoltScene.cs` 2743–2746). A part already
    /// welded into the root is not in that list: it is in the root's own child
    /// list, which [`Self::rebuild`] carries whether or not this call named it.
    fn mark_dirty_links(&mut self, dirty: &[u32], place: &[ScenePrim]) {
        for &root in dirty {
            let linked: Vec<u32> = place
                .iter()
                .filter(|prim| prim.link_root == root && prim.local != root)
                .map(|prim| prim.local)
                .filter(|local| {
                    self.prims.get(local).is_some_and(|held| {
                        held.weld.is_some() && held.link_root == root && held.children.is_empty()
                    })
                })
                .collect();
            self.mark_dirty(root, linked);
        }
    }

    /// `MarkLinksetDirty` (`JoltScene.cs` 2743–2746): the root waits for the
    /// next drain with the children to weld. A root already waiting keeps its
    /// place in the order and takes the new children, as the drain's list of
    /// marked roots does.
    fn mark_dirty(&mut self, root: u32, weld: Vec<u32>) {
        match self.dirty_links.iter_mut().find(|entry| entry.root == root) {
            Some(entry) => {
                for local in weld {
                    if !entry.weld.contains(&local) {
                        entry.weld.push(local);
                    }
                }
            }
            None => self.dirty_links.push(DirtyLink { root, weld }),
        }
    }

    /// `DrainDirtyLinksets` at the top of the next simulate, before the
    /// camera rays and the steps (`JoltScene.cs` 2768–2783, 2802–2803): each
    /// marked root is rebuilt once, in the order it was first marked. A root a
    /// `delink` or an `UnlinkChild` marked has no child to weld, so its
    /// rebuild releases the compound and gives it a body of its own shape.
    pub(crate) fn drain_dirty_links(&mut self) {
        for entry in std::mem::take(&mut self.dirty_links) {
            if self.dirty_seen.remove(&entry.root) {
                self.dirty_roots.retain(|root| *root != entry.root);
            }
            self.rebuild(entry.root, &entry.weld);
        }
        self.drain_dirty_linksets();
    }

    /// `RebuildCompoundNow` for a root (`JoltPrim.cs` 2070–2131), then
    /// `CreateBodyInternal` for its body (569–640). The root's pose and
    /// velocity are its actor's: the last drained state of its body
    /// (`ApplyStepState`, 678–721), or the state it was created with when no
    /// step has drained it since. Each child newly linked in `linked` loses
    /// its own body and is placed on the object where it is now
    /// (`LinkOffsetOf`, 1540–1546); a child already welded is put where the
    /// root has carried it (`SyncFromLink`, 1521–1537). Each part in `linked`
    /// is re-checked at the drain, and one that grew a linkset of its own in
    /// the meantime or whose `link_root` is no longer this root is left as its
    /// own body. With children, the parts' shapes take their densities
    /// relative to the root's, a static compound holds the root's shape at
    /// the origin and each child's at its place in the root body's frame
    /// with the child's local id, and the root's body is replaced by one
    /// dynamic body of that compound. Its mass is the parts' volumes times
    /// their densities (`LinksetMass`,
    /// 1346–1352), and each child keeps its own material
    /// (`SetBodyPartMaterial`). With none left, the root gets a plain body of
    /// its own shape again. The new body carries the root's velocity and is
    /// asleep until the next `advance`. A compound that does not cook leaves
    /// the root's body as it was, as the rebuild's catch does.
    fn rebuild(&mut self, root: u32, linked: &[u32]) {
        let Some(held) = self.prims.get(&root) else {
            // The root left `prims` before this drain — it was welded into
            // another root in the same beat, or it was removed. Its pending
            // children stay the parts with bodies of their own they never
            // stopped being, and nothing names the root that is gone.
            for local in linked {
                if let Some(part) = self.prims.get_mut(local)
                    && part.link_root == root
                {
                    part.link_root = *local;
                }
            }
            return;
        };
        let Some(mut root_part) = held.weld else {
            return;
        };
        let (old_id, old_compound, root_shape, pending) =
            (held.id, held.compound, held.shape, held.pending);
        let _guard = system_lock();
        if !pending {
            // SAFETY:
            // Ownership: the reads neither take nor free the body.
            // Lifetime: `old_id` is the body the root's entry holds; `bodies`
            // lives until `Drop`. The out values are stack locals.
            // Threading: the physics thread holds `system_lock`, outside
            // `Update2`.
            // Bounds: the id is one this system issued, not an index.
            let (position, body, linear, angular) = unsafe { body_state(self.bodies, old_id) };
            root_part.position = position;
            // The prim rotation the pin holds here is its `_orientation`, the
            // value the previous drain wrote with the correction then in
            // effect — which is the one the old body's pose was created with,
            // `body_axis`, and not necessarily `axis`: a re-cook between the
            // drain and this rebuild has already replaced `axis` with the
            // correction the new body will carry. Unwrapping with `body_axis`
            // recovers the pin's `_orientation`; composing the new pose with
            // `axis` is `BodyOrientationOf(_orientation)` (236–237, 2096).
            root_part.prim_rotation =
                crate::physical_limits::quaternion_mul(conjugate(root_part.body_axis), body);
            root_part.body_rotation =
                crate::physical_limits::quaternion_mul(root_part.axis, root_part.prim_rotation);
            root_part.linear = linear;
            root_part.angular = angular;
        }
        let mut children = self
            .prims
            .get_mut(&root)
            .map(|held| std::mem::take(&mut held.children))
            .unwrap_or_default();
        for child in &mut children {
            let (position, prim_rotation) = linked_pose(&root_part, child.offset, child.relative);
            child.part.position = position;
            child.part.prim_rotation = prim_rotation;
            child.part.body_rotation =
                crate::physical_limits::quaternion_mul(child.part.axis, prim_rotation);
        }
        for &local in linked {
            let Some(mut held) = self.prims.remove(&local) else {
                continue;
            };
            // The drain-time re-check. `link` refused a part that was
            // already a root when it was taken, but the weld waits for this
            // loop and the part's state can change in between: its own drain
            // may have given it a compound and children, which makes it a
            // linkset root now, or a later `link` or a `sync_prims`
            // replacement may have given it another root or none. Each of
            // those stays the part it is: the entry goes back into `prims`
            // with its `link_root` reset to itself, so nothing names a root
            // that did not take it and no shape moves into this compound.
            if !held.compound.is_null() || !held.children.is_empty() || held.link_root != root {
                held.link_root = local;
                self.prims.insert(local, held);
                continue;
            }
            let Some(mut part) = held.weld else {
                self.prims.insert(local, held);
                continue;
            };
            // The child's pose now, not the one it was placed with. The drain
            // takes `LinkOffsetOf` from the actor's cache
            // (`RebuildCompoundNow`, `JoltPrim.cs` 2113–2123), and the step
            // state wrote that cache back (`ApplyStepState`, 678–721), so a
            // child that has fallen sits where it has fallen. A body that has
            // not been activated yet holds the pose it was created with.
            if !held.pending {
                // SAFETY:
                // Ownership: the read neither takes nor frees the body, and
                // the body is destroyed just below.
                // Lifetime: `held.id` is the body this entry held; `bodies`
                // lives until `Drop`. The out values are stack locals.
                // Threading: the physics thread holds `system_lock`, outside
                // `Update2`.
                // Bounds: the id is one this system issued, not an index.
                let (position, body, linear, angular) = unsafe { body_state(self.bodies, held.id) };
                part = with_body(part, position, body, linear, angular);
            }
            // SAFETY:
            // Ownership: the entry left `prims`, so this is the one destroy of
            // its body. The re-check above passed it only with no compound and
            // no children of its own, so the one shape it holds moves into the
            // root's child list, whose `remove_prim` and `Drop` are its one
            // destroy, and dropping the entry frees nothing else.
            // Lifetime: `bodies` lives until `Drop`.
            // Threading: the physics thread holds `system_lock`.
            // Bounds: the id is one this system issued.
            unsafe {
                JPH_BodyInterface_RemoveAndDestroyBody(self.bodies, held.id);
                if !held.compound.is_null() {
                    JPH_Shape_Destroy(held.compound);
                }
            }
            self.release_handle(held.id);
            self.retire_wants(held.id);
            let (offset, relative) = link_offset_of(&root_part, part.position, part.prim_rotation);
            self.linked_to.insert(local, root);
            children.push(WeldedChild {
                local,
                shape: held.shape,
                part,
                prim: held.prim,
                cook: held.cook,
                actor: held.actor,
                place: held.place,
                offset,
                relative,
            });
        }
        // `MakeShapePrivate` for the root (`JoltPrim.cs` 2092), before the
        // densities are written (2106), and only when this weld has a child to
        // carry: the pin's call sits inside the `else` of
        // `children == null || children.Count == 0` (2081–2094), and
        // `MayShareShape`'s root arm is `!NeedsOwnDensity || _linkChildren ==
        // null || _linkChildren.Count == 0` (378–380), so a root the drain
        // leaves without a child — the last one `delink`ed, or a `MarkLinksetDirty`
        // over a part that turned out not to weld — is not re-cooked. The count is
        // only known after the drain re-checks each part, which is why the re-cook
        // is here and not before it: the pin's `_linkChildren` already holds the
        // parts its rebuild will weld, and this one takes them out of `prims` as
        // it goes. A root with children may share the shape it holds only while
        // its mass factor is within `OwnDensityMargin` of one (378–380): a concave
        // root that weighs less than its cells' volume is given a density of its
        // own in the linkset, and a density has to land on hulls that carry it.
        let root_shape = if children.is_empty() {
            // No child, so no density has to land on hulls and the pin's 2092
            // call is not made: the shape the part was placed with stays.
            root_shape
        } else {
            // SAFETY:
            // Ownership: the re-cook destroys the root's own shape exactly once,
            // after the cells compound replaces it, and the compound the weld
            // builds takes its own reference to each hull. The root's body is
            // still live here — this function destroys it further down, at the
            // `RemoveAndDestroyBody` below, as `RebuildCompoundNow` orders 2092
            // before 2130 — but Jolt's body holds its shape by count
            // (`Body::mShape` is a `RefConst<Shape>`,
            // `Jolt/Physics/Body/Body.h` 451, counted by `Core/Reference.h`), so
            // releasing the scene's reference leaves the shape alive until that
            // destroy and frees nothing the body reads. Each child's body is
            // already destroyed above, the order the pin's 2089 before 2094 gives.
            // Lifetime: `root_shape` is the pointer the entry held and `bodies`,
            // `system` and `prims` live until `Drop`. Both borrows of `root_part`
            // end with the call, before the two writes below.
            // Threading: `_guard` holds `system_lock` on the physics thread,
            // outside `Update2`, and no step runs against these shapes.
            // Bounds: the re-cook's cells are bounded by `MAX_CELLS` and each
            // cell's points by the ring generator, every one finite; the size is
            // the part's own, checked finite and positive at placement.
            let (shape, mass, scaled) = unsafe {
                let may_share = !needs_own_density(root_shape, root_part.mass_volume);
                make_shape_private(
                    root_shape,
                    root_part.mass_volume,
                    root_part.scaled_base,
                    may_share,
                    root_part.profile.as_ref(),
                )
            };
            root_part.mass_volume = mass;
            root_part.scaled_base = scaled;
            shape
        };
        // The root is in `prims` here: the lookup at the top of this function
        // found it, and nothing between removes it — `link_prim` refuses a part
        // as its own child, so the weld list never names the root, and the drain
        // above removes only the parts `linked` names.
        if let Some(held) = self.prims.get_mut(&root) {
            held.shape = root_shape;
        }
        // `MakeShapePrivate` for each child (`JoltPrim.cs` 2093–2095), in the
        // order the weld list holds them, before the densities are written
        // (2125). A part may share its root's shape only while its own density
        // is the root's and its mass factor is within `OwnDensityMargin` of one
        // (378–380). The recorded case differs in density; a concave part that
        // weighs less than its cells' volume differs in the factor.
        for child in &mut children {
            // SAFETY:
            // Ownership: each re-cook destroys that child's own shape exactly once,
            // and the new one becomes the `WeldedChild`'s, whose `remove_prim` and
            // `Drop` are its one destroy — the child left `prims` above, so nothing
            // else holds either. Its body is already destroyed.
            // Lifetime: `children` lives until the entry is written back or
            // `destroy_held_shapes` runs; `bodies` and `system` live until `Drop`.
            // Both borrows of `child.part` end with the call, before the three
            // writes below.
            // Threading: `_guard` holds `system_lock` on the physics thread, outside
            // `Update2`.
            // Bounds: as for the root's re-cook above — the cells are bounded by
            // `MAX_CELLS`, each point by the ring generator, and the size is the
            // part's own, checked finite and positive at placement.
            let (shape, mass, scaled) = unsafe {
                let may_share = child.part.density == root_part.density
                    && !needs_own_density(child.shape, child.part.mass_volume);
                make_shape_private(
                    child.shape,
                    child.part.mass_volume,
                    child.part.scaled_base,
                    may_share,
                    child.part.profile.as_ref(),
                )
            };
            child.shape = shape;
            child.part.mass_volume = mass;
            child.part.scaled_base = scaled;
        }
        let pose = PosedStatic {
            position: vec3_of(root_part.position),
            rotation: quat_of(root_part.body_rotation),
            friction: root_part.friction,
            restitution: root_part.restitution,
            layer: root_part.layer,
            user_data: u64::from(root),
            sensor: root_part.sensor,
            kinematic: false,
        };
        let velocity = [root_part.linear, root_part.angular];
        // SAFETY:
        // Ownership: the root's entry owns its own shape and each child's
        // shape; `AddShape2` and the compound's create take their own
        // references. The new compound goes into the root's entry, whose
        // `remove_prim` and `Drop` are its one destroy. The old body and the
        // old compound are destroyed here once, after the new compound
        // exists; the body holds its own reference to the shape it is made
        // of.
        // Lifetime: `bodies` and `system` live until `Drop`. The poses are
        // stack locals Jolt copies before each call returns.
        // Threading: the physics thread holds `system_lock`, outside `Update2`.
        // Bounds: a compound has the root and at least one child, the two
        // sub-shapes `StaticCompoundShape` needs. Densities are finite and
        // positive: each is 1000 times a clamped density ratio and a mass
        // factor of two positive volumes. Removing the old body before the
        // create frees the slot the new one takes.
        let rebuilt = unsafe {
            // The mass the new body's record holds when it is not a compound:
            // what `CreateBodyInternal` gives a lone part.
            let mut lone_mass = 0.0;
            let compound = if children.is_empty() {
                None
            } else {
                set_shape_density(
                    root_shape,
                    JOLT_SHAPE_DENSITY * mass_factor(root_shape, root_part.mass_volume),
                );
                for child in &children {
                    set_shape_density(
                        child.shape,
                        JOLT_SHAPE_DENSITY * child.part.density / root_part.density
                            * mass_factor(child.shape, child.part.mass_volume),
                    );
                }
                let Some(compound) = build_compound(root, root_shape, &root_part, &children) else {
                    if let Some(held) = self.prims.get_mut(&root) {
                        held.children = children;
                    }
                    return;
                };
                Some(compound)
            };
            JPH_BodyInterface_RemoveAndDestroyBody(self.bodies, old_id);
            self.release_handle(old_id);
            if let Some(law) = self.sink.law() {
                law.clear_parts(old_id);
            }
            self.retire_wants(old_id);
            let added = match compound {
                Some(compound) => {
                    // `desc.Mass = 0` for a compound, so `ComputeMass` takes
                    // its volume times the root's density;
                    // `SetBodyMass(LinksetMass())` follows the create.
                    let mass =
                        (JPH_Shape_GetVolume(compound) * root_part.density).max(MIN_DYNAMIC_MASS);
                    add_dynamic_posed(
                        self.bodies,
                        compound,
                        &pose,
                        mass,
                        root_part.gravity_factor,
                        velocity,
                    )
                }
                None => {
                    // `LoneMass` for a part with a mass volume, else the
                    // cooked shape's volume times the density, as
                    // `place_prim` gives a lone part.
                    let volume = if root_part.mass_volume > 0.0 {
                        root_part.mass_volume as f32
                    } else {
                        JPH_Shape_GetVolume(root_shape)
                    };
                    let mass = (volume * root_part.density).max(MIN_DYNAMIC_MASS);
                    lone_mass = mass;
                    add_dynamic_posed(
                        self.bodies,
                        root_shape,
                        &pose,
                        mass,
                        root_part.gravity_factor,
                        velocity,
                    )
                }
            };
            if !old_compound.is_null() {
                JPH_Shape_Destroy(old_compound);
            }
            match added {
                Ok(id) => {
                    let body_mass = match compound {
                        Some(compound) => {
                            // `LinksetMass`: `OwnVolume` is the part's own
                            // shape, not the compound.
                            let mut linkset_mass =
                                own_volume(root_shape, root_part.mass_volume) * root_part.density;
                            for child in &children {
                                linkset_mass += own_volume(child.shape, child.part.mass_volume)
                                    * child.part.density;
                            }
                            let mass = linkset_mass.max(MIN_DYNAMIC_MASS);
                            write_body_mass(self.system, id, compound, mass);
                            mass
                        }
                        None => lone_mass,
                    };
                    Ok((id, compound.unwrap_or(std::ptr::null_mut()), body_mass))
                }
                Err(error) => {
                    if let Some(compound) = compound {
                        JPH_Shape_Destroy(compound);
                    }
                    Err(error)
                }
            }
        };
        let Ok((id, compound, body_mass)) = rebuilt else {
            // No body: the root's entry and its children leave the scene.
            for child in &children {
                self.linked_to.remove(&child.local);
            }
            if let Some(mut held) = self.prims.remove(&root) {
                held.compound = std::ptr::null_mut();
                held.children = children;
                Self::destroy_held_shapes(&held, &_guard);
            }
            return;
        };
        self.register_handle(id);
        self.carry_wants(id);
        if !compound.is_null()
            && let Some(law) = self.sink.law()
        {
            let mut users = vec![root];
            let mut materials = vec![(root_part.friction, root_part.restitution)];
            for child in &children {
                users.push(child.local);
                materials.push((child.part.friction, child.part.restitution));
            }
            let mut bits = 0;
            while (1usize << bits) < users.len() {
                bits += 1;
            }
            law.set_parts(
                id,
                CompoundParts {
                    bits,
                    users,
                    materials,
                },
            );
        }
        let count = children.len();
        // The new body above was created with `root_part.body_rotation` =
        // `axis × prim_rotation`, so the correction it carries is `axis` from
        // now on: the next rebuild unwraps this body with it, as the pin's
        // drain would have written the cache with the correction then in
        // effect.
        root_part.body_axis = root_part.axis;
        if let Some(held) = self.prims.get_mut(&root) {
            held.id = id;
            held.compound = compound;
            held.body_mass = body_mass;
            held.children = children;
            held.pending = true;
            held.weld = Some(root_part);
        }
        self.note(format!(
            "RebuildCompound root={root:X} children={count} mass={:08X}",
            body_mass.to_bits()
        ));
    }

    /// The cook and pose inputs a restored part gives
    /// (`JoltScene.cs` 1217–1290, `JoltPrim.cs` 226–247): the analytic kind or
    /// `None` for a profile part, the size the cook and the pose take, the body
    /// rotation and the axis correction a cylinder's body carries.
    fn cook_inputs(prim: &ScenePrim) -> (Option<AnalyticKind>, [f32; 3], [f32; 4], [f32; 4]) {
        match prim.shape {
            ScenePrimShape::Analytic(crate::AnalyticShape::Box { half })
            | ScenePrimShape::Bounds { half } => (
                Some(AnalyticKind::Box),
                [half[0] * 2.0, half[1] * 2.0, half[2] * 2.0],
                prim.rotation,
                IDENTITY_ROTATION,
            ),
            ScenePrimShape::Analytic(crate::AnalyticShape::Sphere { radius }) => (
                Some(AnalyticKind::Sphere),
                [radius * 2.0; 3],
                prim.rotation,
                IDENTITY_ROTATION,
            ),
            ScenePrimShape::Analytic(crate::AnalyticShape::Cylinder {
                half_height,
                radius,
                axis,
            }) => (
                Some(AnalyticKind::Cylinder),
                [radius * 2.0, radius * 2.0, half_height * 2.0],
                crate::analytic::numerics_multiply(axis, prim.rotation),
                axis,
            ),
            ScenePrimShape::Profile(profile) => {
                (None, profile.size, prim.rotation, IDENTITY_ROTATION)
            }
        }
    }

    /// The shape `CookPrimShape` cooks for a part (`JoltScene.cs` 1217–1290)
    /// and what the cook leaves on the actor: `_massVolume` (`JoltPrim.cs` 369,
    /// 421–424), `HullCount` (266, 422) and the kind the winning cook made,
    /// not the kind asked for (`CookMeshShapeCore`'s cells arm falls through
    /// to `hull(mesher)` when the split gives no usable candidate), which the
    /// entry's [`CookFacts`] stores. The analytic fast path, or the
    /// mesher's profile cook under `CookAsHull` and `UseHullList`
    /// (`JoltPrim.cs` 253–262), with the bounding box when the profile cook
    /// gives nothing usable. A profile part is never a mesh asset. The shape
    /// carries one reference the caller owns.
    fn cook_shape(
        &self,
        prim: &ScenePrim,
    ) -> Result<(*mut JPH_Shape, Option<f64>, u32, PrimCookKind), NativeError> {
        let (kind, size, _, _) = Self::cook_inputs(prim);
        let shape_type = if prim.convex { "convex" } else { "prim" };
        let cook = if crate::cook_select::use_hull_list(prim.physical, shape_type) {
            ellipsoid::ProfileCook::Cells
        } else if crate::cook_select::cook_as_hull(prim.physical, shape_type, false, false) {
            ellipsoid::ProfileCook::Hull
        } else {
            ellipsoid::ProfileCook::Mesh {
                two_sided: self.settings.two_sided_meshes,
            }
        };
        let Some(kind) = kind else {
            let ScenePrimShape::Profile(profile) = prim.shape else {
                return Err(NativeError::Cook);
            };
            return Ok(match ellipsoid::cook_profile(&profile, cook) {
                Some((shape, mass_volume, count, cook_kind)) => {
                    (shape, mass_volume, count, cook_kind)
                }
                // `CookPrimShape` 1271–1275: the bounding box, one hull and no
                // mass volume.
                // SAFETY:
                // Ownership: an analytic cook creates one shape and retains
                // nothing else, so the reference returned is the caller's one
                // reference: `place_prim` and `recook_prim` each destroy it,
                // and a body that is not created leaves it owned here.
                // Lifetime: the half extents are copied out of `prim` onto the
                // stack, and `bodies` and `system` live until `Drop`.
                // Threading: the caller is the physics thread holding
                // `system_lock`, outside `Update2`, as every other cook here is.
                // Bounds: the size is finite and positive — every caller checks
                // it before this runs — so the half extents and the clamped
                // convex radius are too.
                None => (
                    unsafe { cook_analytic(AnalyticKind::Box, size) }?.0,
                    None,
                    1,
                    PrimCookKind::Analytic,
                ),
            });
        };
        // SAFETY:
        // Ownership: as the branch above — one analytic cook, one reference the
        // caller destroys, and nothing retained.
        // Lifetime: the half extents are stack copies, and `system` lives until
        // `Drop`.
        // Threading: the physics thread holds `system_lock`, outside `Update2`.
        // Bounds: the size is finite and positive, checked by every caller, so
        // a cylinder's clamped radius is positive and a box's convex radius
        // stays inside the half extent.
        Ok((
            unsafe { cook_analytic(kind, size) }?.0,
            None,
            1,
            PrimCookKind::Analytic,
        ))
    }

    /// One restored prim at its world pose. An analytic part's cooked shape
    /// is `CookPrimShape`'s, as in [`Self::add_analytic_static`]. A profile
    /// part goes through the mesher cook, and the bounding box when that
    /// gives nothing usable (`JoltScene.cs` 1262–1275).
    fn place_prim(&mut self, prim: &ScenePrim) -> Result<(), NativeError> {
        let (_, size, rotation, axis_correction) = Self::cook_inputs(prim);
        if !size.iter().all(|v| v.is_finite() && *v > 0.0)
            || !prim.position.iter().all(|v| v.is_finite())
            || !rotation.iter().all(|v| v.is_finite())
        {
            return Err(NativeError::Bounds);
        }
        self.admit_body()?;
        // `JoltPrim.BodyLayer` (`JoltPrim.cs` 241–245).
        let layer = if prim.sensor {
            LAYER_SENSOR
        } else if prim.phantom {
            LAYER_PHANTOM
        } else if prim.physical {
            LAYER_DYNAMIC
        } else {
            LAYER_STATIC
        };
        // `_pbs`'s shape fields and `_size`, which the weld's re-cook reads
        // (`MakeShapePrivate`, `JoltPrim.cs` 389–397). An analytic part has no
        // profile and never takes it.
        let profile = match prim.shape {
            ScenePrimShape::Profile(profile) => Some(profile),
            _ => None,
        };
        let gravity_z = self.settings.gravity_z;
        let (friction, restitution) = prim.material();
        // The actor's stored fields, as `AddToPhysics` hands them
        // (`SceneObjectPart.cs` 5070–5076): the setters clamp a finite value
        // and refuse a non-finite one, leaving the start (`JoltPrim.cs`
        // 1297, 1441). A density the create never stored reads as `0`, the
        // getter's "use `BodyDesc.Default.Density`" (`JoltPrim.cs` 1294).
        let actor = ActorFields {
            friction,
            restitution,
            sim_density: match prim.dynamics {
                Some(dynamics) if dynamics.density.is_finite() => {
                    dynamics.density.clamp(PRIM_MIN_DENSITY, PRIM_MAX_DENSITY)
                }
                Some(_) => 0.0,
                None => SIM_DENSITY,
            },
            gravity_modifier: match prim.dynamics {
                Some(dynamics) if dynamics.gravity_modifier.is_finite() => dynamics
                    .gravity_modifier
                    .clamp(PRIM_MIN_GRAVITY_MODIFIER, PRIM_MAX_GRAVITY_MODIFIER),
                _ => 1.0,
            },
            buoyancy: match prim.dynamics {
                Some(dynamics) if dynamics.buoyancy.is_finite() => dynamics.buoyancy,
                _ => 0.0,
            },
        };
        // The box `WakeWhatRestsOn` would query around this part: the prim's
        // own size and orientation, not the body's axis-corrected one.
        let place = PlacedBox {
            center: prim.position,
            half: [size[0] * 0.5, size[1] * 0.5, size[2] * 0.5],
            rotation: prim.rotation,
        };
        let _guard = system_lock();
        // SAFETY:
        // Ownership: the cooked shape and the body id go into `prims` once
        // both exist. A body that is not created leaves the shape owned here,
        // and it is destroyed before this returns. `remove_prim` and `Drop`
        // are the one destroy of a stored entry, body first.
        // Lifetime: `bodies` lives until `Drop`. The cook's settings objects
        // are destroyed inside the cook before it returns. `pose` is a local
        // Jolt copies before the create returns.
        // Threading: the physics thread holds `system_lock`.
        // Bounds: `admit_body` keeps the stored bodies inside the configured
        // `MaxBodies` less the terrain slot. The sizes are finite and
        // positive, so the half extents and the clamped convex radius are too.
        // A mesher cook checks every triangle index against its point count.
        // A physical body never gets a triangle mesh, so a kinematic or
        // dynamic body's mass properties have a volume, and a dynamic body's
        // mass is at least `MIN_DYNAMIC_MASS`.
        let id = unsafe {
            // `_massVolume`: the real volume a concave part cooked as cells
            // weighs (`JoltScene.cs` 1214–1222); 0 for any other cook.
            // `HullCount` (`JoltPrim.cs` 266, 422): the winning candidate's
            // cell count, else 1, beside the winning kind the entry stores.
            // `_massFactor` (`ShapeMassFactorOf`, 1339–1343) follows the cook.
            let (shape, mass_volume, hulls, cook_kind) = self.cook_shape(prim)?;
            let factor = mass_factor(shape, mass_volume.unwrap_or(0.0));
            // A decorated shape is the scaled record the cells cook builds over
            // the unit cells compound, and that compound is a shape registered
            // in its own right (`ScaledFromBase`, `JoltScene.cs` 1512–1531), so
            // the part costs two live shapes and not one. The read takes no
            // reference and the shape is the one just cooked, held here until
            // the entry exists or the cook below destroys it.
            let scaled_base =
                oxijolt_sys::JPH_Shape_GetType(shape) == oxijolt_sys::JPH_ShapeType_Decorated;
            let pose = PosedStatic {
                position: JPH_Vec3 {
                    x: prim.position[0],
                    y: prim.position[1],
                    z: prim.position[2],
                },
                rotation: JPH_Quat {
                    x: rotation[0],
                    y: rotation[1],
                    z: rotation[2],
                    w: rotation[3],
                },
                // `desc.Friction` and `desc.Restitution` (`JoltPrim.cs`
                // 579–580): the part's, set on the actor before its body.
                friction,
                restitution,
                layer,
                user_data: u64::from(prim.local),
                // `desc.IsSensor = _isVolumeDetect` (`JoltPrim.cs` 577–578):
                // rays still see a detector, bodies pass through it.
                sensor: prim.sensor,
                kinematic: prim.physical,
            };
            let mut weld = None;
            // `JoltBodyRecord.Mass`: what the backend computes for a dynamic
            // body, and 0 for one that is not (`JoltPhysicsBackend.cs`
            // 2113–2123 and 5499).
            let mut body_mass = 0.0;
            let added = match prim.dynamics {
                Some(dynamics) => {
                    let density = dynamics.physical_density();
                    let gravity_factor = dynamics.gravity_factor(gravity_z);
                    weld = Some(WeldPart {
                        position: prim.position,
                        prim_rotation: prim.rotation,
                        axis: axis_correction,
                        // The body below is created with `rotation` =
                        // `BodyOrientationOf(prim.rotation)`, so the correction
                        // it was created with is this one.
                        body_axis: axis_correction,
                        body_rotation: rotation,
                        linear: [0.0; 3],
                        angular: [0.0; 3],
                        density,
                        mass_volume: mass_volume.filter(|v| *v > 0.0).unwrap_or(0.0),
                        profile,
                        scaled_base,
                        friction,
                        restitution,
                        gravity_factor,
                        layer,
                        sensor: prim.sensor,
                    });
                    // `desc.Mass`: `LoneMass` for a part with a mass volume,
                    // else 0, and the backend's `ComputeMass` takes the
                    // cooked shape's volume times the density
                    // (`JoltPrim.cs` 1322 and 586–588,
                    // `JoltPhysicsBackend.cs` 2192–2199).
                    // `OwnVolume` (`JoltPrim.cs` 1320) and `LoneMass`
                    // (1322): the `double` cast to `float` where it is used.
                    let volume = match mass_volume {
                        Some(volume) if volume > 0.0 => volume as f32,
                        _ => JPH_Shape_GetVolume(shape),
                    };
                    let mass = (volume * density).max(MIN_DYNAMIC_MASS);
                    body_mass = mass;
                    add_dynamic_posed(
                        self.bodies,
                        shape,
                        &pose,
                        mass,
                        gravity_factor,
                        [[0.0; 3]; 2],
                    )
                }
                None => add_posed_static(self.bodies, shape, &pose),
            };
            match added {
                Ok(id) => {
                    self.prims.insert(
                        prim.local,
                        HeldPrim {
                            id,
                            shape,
                            axis: axis_correction,
                            compound: std::ptr::null_mut(),
                            body_mass,
                            children: Vec::new(),
                            pending: prim.dynamics.is_some(),
                            weld,
                            // A placed part's body is born at rest, and the
                            // actor's cache starts at the same zero.
                            motion: RetainedMotion::default(),
                            link_root: prim.link_root,
                            prim: *prim,
                            cook: CookFacts {
                                kind: cook_kind,
                                hulls,
                                mass_volume,
                                mass_factor: factor,
                            },
                            actor,
                            place,
                        },
                    );
                    id
                }
                Err(error) => {
                    JPH_Shape_Destroy(shape);
                    return Err(error);
                }
            }
        };
        self.register_handle(id);
        self.carry_wants(id);
        self.note(format!(
            "CreateBody prim user={:X} pos={} layer={layer} kinematic={} dynamic={}",
            prim.local,
            fmt3(prim.position),
            prim.physical && prim.dynamics.is_none(),
            prim.dynamics.is_some()
        ));
        Ok(())
    }

    /// `PhysicsActor.Size` and `Shape` for the parts the frame changed
    /// (`JoltPrim.cs` 1141–1168). Each re-cooks where it is, so a part the
    /// scene holds keeps what holds it: a lone part's body and its handle
    /// (`Rebuild` 962–984), a welded part's place in its root's compound
    /// (`RecookLinkedShape` 494–509). A part the scene does not hold is placed
    /// as [`Self::sync_prims`] places it, which is `Rebuild`'s
    /// `if (!_body.IsValid) Build()` branch (967–968). Returns how many were
    /// applied, so a caller can see a part the guard refused: the count is the
    /// only readout the channel gives, and each refusal is also noted in the
    /// call trace beside the parts that were applied. A welded part's new shape
    /// reaches its root's compound at the next [`Self::drain_dirty_links`], as
    /// `RecookLinkedShape`'s `MarkLinksetDirty` does: the root is marked here
    /// and rebuilt on the next heartbeat, before that heartbeat's rays and
    /// steps.
    pub(crate) fn recook_prims(&mut self, place: &[ScenePrim]) -> usize {
        let mut dirty: Vec<u32> = Vec::new();
        let mut applied = 0;
        for prim in place {
            match self.recook_prim(prim, &mut dirty) {
                Ok(true) => applied += 1,
                // `NonFiniteGuard.Rejected` returns before the assignment, so a
                // refused part keeps its body, its shape and its pose. The
                // refusal is noted as the placement refusals are and left out of
                // the applied count, which is what the caller compares. The
                // size and the variant are both written: `Bounds` is the
                // guard's existing error and its message names a region bound,
                // which is not always what was refused.
                Err(error) => {
                    let (_, size, _, _) = Self::cook_inputs(prim);
                    self.note(format!(
                        "RecookRejected prim={:X} size={} reason={error:?}",
                        prim.local,
                        fmt3(size)
                    ));
                }
                // No body and no weld: `Rebuild` builds one.
                Ok(false) => {
                    self.remove_prim(prim.local, &mut dirty);
                    if self.admit_body().is_ok() && self.place_prim(prim).is_ok() {
                        applied += 1;
                        let root = prim.link_root;
                        // `SceneObjectPart.AddToPhysics` links a physical
                        // child's new actor to its root's
                        // (`SceneObjectPart.cs` 5123–5133).
                        if prim.dynamics.is_some()
                            && root != prim.local
                            && self
                                .prims
                                .get(&root)
                                .is_some_and(|held| held.weld.is_some())
                            && !dirty.contains(&root)
                        {
                            dirty.push(root);
                        }
                    }
                }
            }
        }
        self.mark_dirty_links(&dirty, place);
        applied
    }

    /// `JoltPrim.Size` and `Shape` on one part the scene holds
    /// (`JoltPrim.cs` 1141–1168, 960–984, 494–509).
    ///
    /// A non-finite or non-positive size, or a non-finite pose, is refused and
    /// leaves the part exactly as it was, as `NonFiniteGuard.OkSize` does
    /// before the assignment (1146). The cook runs first, so a cook that gives
    /// nothing also leaves the part alone.
    ///
    /// A lone part keeps its body: `Rebuild` swaps the new shape on with
    /// `recomputeMass: false`, so the body stays at its current transform
    /// (974), writes the mass its new shape gives a physical part
    /// (`SetLoneBodyMass` 1326–1332, whose `OwnVolume` 1320 weighs the cells'
    /// real volume when there is one), and releases the old handle (979–980).
    /// The old shape's contacts go with the swap: the engine drops a body's
    /// manifolds when its shape changes, so what the old geometry was touching
    /// is no longer reported.
    ///
    /// A compound root and a welded part take `RecookLinkedShape` (497–509):
    /// their own shape is re-cooked and the old handle released — the compound
    /// holds its own reference until the rebuild releases it — and the root is
    /// marked for [`Self::drain_dirty_links`], which replaces the root's body
    /// at the top of the next heartbeat.
    ///
    /// The re-cook carries the new axis correction where the part is held, as
    /// the pin carries it on the actor: `Rebuild` (972) and `RecookLinkedShape`
    /// (502) both run `_shape = CookOwnShape(out _axisCorrection,
    /// out _shapeKind)`, the next `RebuildCompoundNow` places a child with
    /// `c.BodyOrientationOf(c._orientation)` (2119) and `CreateBodyInternal`
    /// gives the root's body `BodyOrientationOf(_orientation)` (572), and the
    /// drain undoes the same correction (693). A stale one would turn a part
    /// re-cooked to or from a cylinder a quarter turn off the pin, so the
    /// welded child's `part.axis`, the entry's `axis` and, for a part with a
    /// weld, its `WeldPart.axis` all take the correction this cook returned.
    /// The rebuild that follows composes a new root body from the prim rotation
    /// the pin's drain last wrote: [`Self::rebuild`] recovers it by unwrapping
    /// the old body with the correction then in effect — `WeldPart.body_axis`,
    /// the one the current body's pose was created with — and not with `axis`,
    /// which this re-cook has already replaced, and composes the new pose with
    /// the new one, which is `BodyOrientationOf(_orientation)` (236–237,
    /// 2096). A root that skipped this would stand its re-cooked cylinder on
    /// the old body's pose, a quarter turn off, and the recorded `cylroot`
    /// case witnesses it.
    ///
    /// The stored weld pair the rebuild's re-cook reads follows the swap too:
    /// `WeldPart.profile` is the part's own `_pbs` fields and `_size`
    /// (`MakeShapePrivate`, `JoltPrim.cs` 389–397) and `WeldPart.scaled_base`
    /// says whether its shape is the scaled record over the unit cells
    /// compound. The pin's `Size` setter leaves the new `_size` before
    /// `Rebuild` (1141–1153) and `CookOwnShape` (409–427) cooks a part that
    /// may not share from the part's live fields, so a resize that kept the
    /// stored pair would have the next `RebuildCompoundNow` re-cook that
    /// part's cells at the old size; all three branches carry the pair the
    /// new cook produced.
    ///
    /// `Ok(true)` is an applied change, `Ok(false)` is a part the scene does not
    /// hold, and `Err` is a refusal.
    fn recook_prim(&mut self, prim: &ScenePrim, dirty: &mut Vec<u32>) -> Result<bool, NativeError> {
        let (_, size, rotation, axis_correction) = Self::cook_inputs(prim);
        if !size.iter().all(|v| v.is_finite() && *v > 0.0)
            || !prim.position.iter().all(|v| v.is_finite())
            || !rotation.iter().all(|v| v.is_finite())
        {
            return Err(NativeError::Bounds);
        }
        // The half extents the pin's `Size` setter leaves on `_size` before
        // `Rebuild` (`JoltPrim.cs` 1141–1151), so the `WakeWhatRestsOn`
        // query (1129–1137) a later `SetContactMaterial` (1431) runs reads
        // the resized box. Every branch below carries the new size onto the
        // wake box its part holds, and a refused re-cook leaves the old one,
        // as the pin's refusal before the assignment leaves `_size` old.
        let half = [size[0] * 0.5, size[1] * 0.5, size[2] * 0.5];
        let welded_root = self.linked_to.get(&prim.local).copied();
        let entry = self.prims.get(&prim.local).map(|held| held.compound);
        if entry.is_none() && welded_root.is_none() {
            return Ok(false);
        }
        // A compound root is the part whose own entry holds a compound; a lone
        // part's entry does not.
        let compound_root = entry.is_some_and(|compound| !compound.is_null());
        let _guard = system_lock();
        // The four facts the pin's actor keeps from the cook (`CookOwnShape`,
        // `JoltPrim.cs` 421–424): `_shapeKind`'s side, `HullCount`,
        // `_massVolume` and `_massFactor`. Every branch below writes them onto
        // whatever holds the part, because the pin's cook rewrites them on the
        // actor on every route that reaches one — `Rebuild` (974),
        // `RecookLinkedShape` (502) and `RecreateBody` (1210) all run
        // `CookOwnShape` — and a part's entry is that actor.
        let (shape, mass_volume, hulls, cook_kind) = self.cook_shape(prim)?;
        // `_pbs`'s shape fields and `_size`, which the weld's re-cook reads
        // (`MakeShapePrivate`, `JoltPrim.cs` 389–397), after this resize: the
        // pin's `Size` setter leaves the new `_size` on the actor before
        // `Rebuild` (1141–1153), so the next `RebuildCompoundNow` re-cooks a
        // part that may not share at its new size (`CookOwnShape` 409–427).
        // An analytic part has no profile and never takes it.
        let profile = match prim.shape {
            ScenePrimShape::Profile(profile) => Some(profile),
            _ => None,
        };
        // The scaled-record flag for the shape this re-cook just produced, as
        // the placement reads it for the shape it cooks (`ScaledFromBase`,
        // `JoltScene.cs` 1512–1531): the entry stores it beside the profile so
        // the rebuild's budget count and its re-cook read the shape the part
        // holds now.
        // SAFETY:
        // Ownership: the shape is the one `cook_shape` returned and this method
        // owns; the type read takes no reference and destroys nothing, and the
        // shape is held here until the entry or the body takes it below.
        // Lifetime: `bodies` and `system` live until `Drop`, and `_guard` is
        // held across every call below.
        // Threading: the physics thread holds `system_lock`, outside `Update2`.
        // Bounds: the shape is one this system cooked in this call; the type
        // read indexes nothing.
        let scaled_base = unsafe {
            oxijolt_sys::JPH_Shape_GetType(shape) == oxijolt_sys::JPH_ShapeType_Decorated
        };
        // `_massFactor` (`CookOwnShape`, `JoltPrim.cs` 424): the cook's own
        // reading of the shape it left — the weight over the cells' volume, and
        // one when the cook weighed nothing. It joins the kind, the hulls and
        // the volume below, as the pin's actor keeps all four together on every
        // cook. The read takes no reference, and the shape is the one this call
        // cooked, still owned here until the branch below hands it on.
        // SAFETY:
        // Ownership: `shape` is the one `cook_shape` returned and this method
        // owns; `mass_factor` reads its volume and retains nothing, and the
        // shape is not destroyed until after this call.
        // Lifetime: `bodies` and `system` live until `Drop`, and `_guard` is
        // held across every call below.
        // Threading: the physics thread holds `system_lock`, outside `Update2`.
        // Bounds: the shape is one this system cooked in this call; the read
        // indexes nothing.
        let factor = unsafe { mass_factor(shape, mass_volume.unwrap_or(0.0)) };
        // SAFETY:
        // Ownership: the cooked shape carries one reference this method owns.
        // `SetShape` retains the body's own before the old handle is destroyed,
        // and a compound created later retains the part's shape the same way, so
        // the one destroy here is the last reference the scene holds outside the
        // engine. The body id is one an entry of `prims` holds; it is not taken
        // or freed.
        // Lifetime: `bodies` and `system` live until `Drop`, and `_guard` is
        // held across every call below.
        // Threading: the physics thread holds `system_lock`, outside `Update2`.
        // Bounds: the id is one this system issued, not an index. The mass is a
        // finite positive volume times a finite positive density, floored like
        // `LoneMass` (1322); a non-finite or negative volume is refused instead
        // of written.
        unsafe {
            if let Some(root) = welded_root {
                // A welded part: its shape lives in its root's child list.
                let Some(held) = self.prims.get_mut(&root) else {
                    JPH_Shape_Destroy(shape);
                    return Err(NativeError::Bounds);
                };
                let Some(child) = held.children.iter_mut().find(|c| c.local == prim.local) else {
                    JPH_Shape_Destroy(shape);
                    return Err(NativeError::Bounds);
                };
                let previous = std::mem::replace(&mut child.shape, shape);
                // `_axisCorrection` on the child's actor, which the next
                // `RebuildCompoundNow` places it with (2119).
                child.part.axis = axis_correction;
                child.part.mass_volume = mass_volume.filter(|v| *v > 0.0).unwrap_or(0.0);
                // The stored pair the next rebuild's re-cook reads follows the
                // swap, as the pin's live `_pbs` and `_size` do.
                child.part.profile = profile;
                child.part.scaled_base = scaled_base;
                // The wake box a delink carries onto the part's new entry
                // follows the new size too.
                child.place.half = half;
                // The descriptor and the cook facts a `delink` gives the part's
                // own entry back follow the swap, as the pin's actor fields do.
                // The `Size` and `Shape` setters write `_size` and `_pbs` before
                // `Rebuild` (`JoltPrim.cs` 1141–1153, 1155–1163), and
                // `RecreateBody` re-cooks from those live fields (1210), so a
                // child re-cooked at a new size that left `child.prim` at the
                // placement would have a `delink` hand its entry back the old
                // descriptor and the next toggle recreate the body at the old
                // size and shape. The toggle's own `physical` and `dynamics`
                // stay: which flag the part carries and which material its body
                // was built from are not what a `Size` or `Shape` setter writes,
                // and `set_prim_physical` mirrors both onto the descriptor when
                // it recreates the body.
                child.prim.shape = prim.shape;
                child.prim.convex = prim.convex;
                child.cook = CookFacts {
                    kind: cook_kind,
                    hulls,
                    mass_volume,
                    mass_factor: factor,
                };
                if !previous.is_null() {
                    JPH_Shape_Destroy(previous);
                }
                if !dirty.contains(&root) {
                    dirty.push(root);
                }
                self.note(format!(
                    "RecookLinkedShape root={root:X} part={:X}",
                    prim.local
                ));
                return Ok(true);
            }
            let Some(held) = self.prims.get_mut(&prim.local) else {
                JPH_Shape_Destroy(shape);
                return Err(NativeError::Bounds);
            };
            if compound_root {
                // A compound root: `RecookLinkedShape` on the root's own shape.
                let previous = std::mem::replace(&mut held.shape, shape);
                // The entry's copy for the readout and the `weld`'s for the
                // rebuild, which gives the root's new body
                // `BodyOrientationOf(_orientation)` (572).
                held.axis = axis_correction;
                held.place.half = half;
                if let Some(part) = held.weld.as_mut() {
                    part.axis = axis_correction;
                    part.mass_volume = mass_volume.filter(|v| *v > 0.0).unwrap_or(0.0);
                    // As the welded child's: the rebuild re-cooks the root's
                    // cells from these when it may not share.
                    part.profile = profile;
                    part.scaled_base = scaled_base;
                }
                // As the welded child's: the entry's own descriptor and cook
                // facts follow the swap. The pin's `RecookLinkedShape` (494–509)
                // runs `CookOwnShape` on the root's actor, which rewrites
                // `_shapeKind`, `HullCount`, `_massVolume` and `_massFactor`
                // (421–424) and leaves `_pbs` and `_size` as the `Shape` and
                // `Size` setters wrote them (1141–1163), so the entry — the
                // actor's store here — takes the new shape's fields and the new
                // cook's four facts. A later `RecreateBody` on this root, or a
                // `rebuild` carrying `held.prim` and `held.cook` onto a child,
                // reads what the part holds now and not what it was placed with.
                held.prim.shape = prim.shape;
                held.prim.convex = prim.convex;
                held.cook = CookFacts {
                    kind: cook_kind,
                    hulls,
                    mass_volume,
                    mass_factor: factor,
                };
                if !previous.is_null() {
                    JPH_Shape_Destroy(previous);
                }
                if !dirty.contains(&prim.local) {
                    dirty.push(prim.local);
                }
                self.note(format!("RecookLinkedShape root={:X}", prim.local));
                return Ok(true);
            }
            // A lone part: the body stays and takes the new shape.
            let id = held.id;
            let density = held.weld.map(|part| part.density);
            // `Rebuild` 974 swaps the shape on first, with `recomputeMass:
            // false`, so the body keeps its transform; the mass of a physical
            // part follows (977-978, `SetLoneBodyMass` 1326-1332).
            JPH_BodyInterface_SetShape(self.bodies, id, shape, false, JPH_Activation_DontActivate);
            if let Some(density) = density {
                // `SetLoneBodyMass`: a part with a mass volume weighs that
                // volume times its density, floored as `LoneMass` (1322) is;
                // any other volume is the cooked shape's own. A body the engine
                // does not move keeps the mass it was created with, as
                // `SetBodyDensity` does when the motion type is not dynamic.
                if JPH_BodyInterface_GetMotionType(self.bodies, id) == JPH_MotionType_Dynamic {
                    let volume = match mass_volume {
                        Some(volume) if volume > 0.0 => volume as f32,
                        _ => JPH_Shape_GetVolume(shape),
                    };
                    if volume.is_finite() && volume >= 0.0 {
                        let mass = (volume * density).max(MIN_DYNAMIC_MASS);
                        write_body_mass(self.system, id, shape, mass);
                        // `JoltBodyRecord.Mass`: the backend records what it
                        // wrote, on both paths `SetLoneBodyMass` takes —
                        // `SetBodyMass` (`JoltPhysicsBackend.cs` 2413) and
                        // `SetBodyDensity` (2610) — and `GetBodyMass` (2520–2523)
                        // reads the record, not the engine. The mass this entry
                        // caches therefore follows the swap and not the create,
                        // as a rebuild's `LinksetMass` follows it too.
                        held.body_mass = mass;
                    }
                }
            }
            // The body keeps its transform, so the correction moves no body
            // here; the readout undoes it as the pin's drain does (693), from
            // the entry's copy and from the weld's, which `with_body` writes
            // the prim rotation back with.
            held.axis = axis_correction;
            held.place.half = half;
            if let Some(part) = held.weld.as_mut() {
                part.axis = axis_correction;
                part.mass_volume = mass_volume.filter(|v| *v > 0.0).unwrap_or(0.0);
                // As the welded child's: the pair the rebuild's re-cook reads.
                part.profile = profile;
                part.scaled_base = scaled_base;
            }
            // The entry's descriptor and cook facts follow the swap, as in the
            // other two branches: the pin's `Rebuild` runs `CookOwnShape` on the
            // actor (972–974), which rewrites its four cook facts (421–424), and
            // the `Size` and `Shape` setters leave `_size` and `_pbs` before it
            // (1141–1163). `set_prim_physical` takes `stored_prim` from this
            // descriptor (`JoltPrim.cs` 1196–1221's `RecreateBody` re-cooks from
            // the live `_pbs` and `_size`), so leaving it at the placement would
            // recreate the body at the old size and shape after a resize, and
            // `prim_body_state` would answer the placement's kind, hulls, volume
            // and factor. The toggle's own `physical` and `dynamics` stay, as in
            // the other branches.
            held.prim.shape = prim.shape;
            held.prim.convex = prim.convex;
            held.cook = CookFacts {
                kind: cook_kind,
                hulls,
                mass_volume,
                mass_factor: factor,
            };
            let previous = std::mem::replace(&mut held.shape, shape);
            if !previous.is_null() {
                JPH_Shape_Destroy(previous);
            }
        }
        self.note(format!(
            "Rebuild prim user={:X} hulls={hulls} size={}",
            prim.local,
            fmt3(size)
        ));
        Ok(true)
    }

    /// `SetContactMaterial` for a placed part whose friction or restitution
    /// changed and nothing else (`JoltPrim.cs` 1382–1432): the body keeps its
    /// pose and velocity. A part of a welded linkset changes its own entry
    /// in the compound's table (`SetBodyPartMaterial`, `JoltPhysicsBackend.cs`
    /// 2661–2690); any other part's body takes the material. A dynamic body
    /// that is not waiting for its first activation is woken (`WakeBody`,
    /// 1370–1374). Returns false for a part with no body.
    pub(crate) fn set_prim_material(
        &mut self,
        local: u32,
        friction: f32,
        restitution: f32,
    ) -> bool {
        // The frame's path hands the part's stored pair, and the part's own
        // setters refuse what the actor's would (`SceneObjectPart.cs`
        // 2024–2065), so a non-finite value here keeps the create's wood,
        // the part's default (`SceneObjectPart.cs` 410–411).
        let (friction, restitution) = actor_material(friction, restitution);
        self.set_contact_material(local, friction, restitution)
            .found()
    }

    /// `JoltPrim.Friction` (`JoltPrim.cs` 1382–1390) on a placed part: a
    /// non-finite value is refused and the stored one stays, a finite one
    /// clamps to 0..=255, and the set runs through
    /// [`Self::set_contact_material`] with the stored restitution. A part
    /// that is not placed refuses nothing, because no setter ran on it.
    pub(crate) fn set_prim_friction(&mut self, local: u32, value: f32) -> PrimSet {
        let Some(stored) = self.stored_actor(local) else {
            return PrimSet::Missing;
        };
        let Some(friction) = crate::materials::friction_set(value) else {
            self.note(format!(
                "Friction refused user={local:X} value={:08X}",
                value.to_bits()
            ));
            return PrimSet::Rejected;
        };
        self.set_contact_material(local, friction, stored.restitution)
    }

    /// `JoltPrim.Restitution` (`JoltPrim.cs` 1392–1400) on a placed part: a
    /// non-finite value is refused and the stored one stays, a finite one
    /// clamps to 0..=1, and the set runs through
    /// [`Self::set_contact_material`] with the stored friction.
    pub(crate) fn set_prim_restitution(&mut self, local: u32, value: f32) -> PrimSet {
        let Some(stored) = self.stored_actor(local) else {
            return PrimSet::Missing;
        };
        let Some(restitution) = crate::materials::restitution_set(value) else {
            self.note(format!(
                "Restitution refused user={local:X} value={:08X}",
                value.to_bits()
            ));
            return PrimSet::Rejected;
        };
        self.set_contact_material(local, stored.friction, restitution)
    }

    /// `JoltPrim.SetMaterial` (`JoltPrim.cs` 1402–1410) on a placed part:
    /// the behaviour's table row for `PRIM_MATERIAL`, which
    /// [`crate::materials::preset_material`] selects. An index outside the
    /// table is ignored and changes nothing. The row runs through
    /// [`Self::set_contact_material`], so an equal row wakes nothing.
    pub(crate) fn set_prim_preset(&mut self, local: u32, material: i32) -> PrimSet {
        // Placement first, as in the other three setters: an entry that names
        // no placed part is `Missing` whatever the index is, and the batch
        // counts must not claim a part that does not exist.
        if self.stored_actor(local).is_none() {
            return PrimSet::Missing;
        }
        let Some((friction, restitution)) =
            crate::materials::preset_material(self.settings.basic_forces, material)
        else {
            self.note(format!(
                "SetMaterial ignored user={local:X} material={material}"
            ));
            return PrimSet::Ignored;
        };
        self.set_contact_material(local, friction, restitution)
    }

    /// `[Jolt] BasicForcesBehaviour`, the table `SetMaterial` reads. The C#
    /// scene reads its config field on every call (`MaterialTableFor`,
    /// `JoltPrim.cs` 113–114 and 1407), so the scene takes a new behaviour
    /// between calls; the materials recording switches it to replay both
    /// tables on one run.
    pub(crate) fn set_basic_forces(&mut self, behaviour: BasicForces) {
        self.settings.basic_forces = behaviour;
    }

    /// `JoltPrim.Density` (`JoltPrim.cs` 1292–1309) on a placed part: a
    /// non-finite value is refused and the stored one stays, a finite one
    /// clamps to 1..=22587, and an unchanged one runs nothing. A child or a
    /// compound root marks its root dirty, which [`Self::advance`] rebuilds
    /// (`MarkLinksetDirty`, `JoltScene.cs` 2743–2746 and 2768–2783); any
    /// other body takes the new mass now (`ApplyMass`, 1356–1365, through
    /// `SetBodyDensity`, `JoltPhysicsBackend.cs` 2594–2617) and wakes. A
    /// non-physical part stores the value and writes nothing.
    pub(crate) fn set_prim_density(&mut self, local: u32, value: f32) -> PrimSet {
        let Some(stored) = self.stored_actor(local) else {
            return PrimSet::Missing;
        };
        let Some(clamped) = crate::materials::density_set(value) else {
            self.note(format!(
                "Density refused user={local:X} value={:08X}",
                value.to_bits()
            ));
            return PrimSet::Rejected;
        };
        if stored.sim_density == clamped {
            return PrimSet::Unchanged;
        }
        // The root a weld marks: the part's own when it is a child, and the
        // part itself when it is a compound root (`JoltPrim.cs` 1303–1305).
        let dirty_root = match self.prims.get(&local) {
            Some(held) if !held.children.is_empty() => Some(local),
            Some(_) => None,
            None => self.linked_to.get(&local).copied(),
        };
        // `_simDensity` on the part's actor, and the derived `PhysicalDensity`
        // the rebuild and the mass read (`JoltPrim.cs` 1311).
        let physical = clamped * DENSITY_SCALE;
        if let Some(held) = self.prims.get_mut(&local) {
            held.actor.sim_density = clamped;
            if let Some(part) = held.weld.as_mut() {
                part.density = physical;
            }
        } else if let Some(root) = self.linked_to.get(&local).copied()
            && let Some(held) = self.prims.get_mut(&root)
            && let Some(child) = held.children.iter_mut().find(|c| c.local == local)
        {
            child.actor.sim_density = clamped;
            child.part.density = physical;
        }
        if let Some(root) = dirty_root {
            // `MarkLinksetDirty`: the rebuild runs at the top of the next
            // simulate, not here (`JoltScene.cs` 2796–2801). C#'s set makes
            // the duplicate check O(1); `dirty_roots` keeps the mark order.
            if self.dirty_seen.insert(root) {
                self.dirty_roots.push(root);
            }
            self.note(format!("MarkLinksetDirty root={root:X} user={local:X}"));
            return PrimSet::Applied;
        }
        // `ApplyMass` (1356–1365): a non-physical part writes nothing, and a
        // lone physical body takes `SetLoneBodyMass` (1325–1331): its mass
        // volume times the density when the cook gave one, else the shape's
        // volume, at least `MIN_DYNAMIC_MASS`.
        let Some(held) = self.prims.get(&local) else {
            return PrimSet::Applied;
        };
        let Some(weld) = held.weld else {
            return PrimSet::Applied;
        };
        let (id, pending, mass_volume) = (held.id, held.pending, weld.mass_volume);
        let shape = held.shape;
        let physical_density = held.actor.physical_density();
        let mass = {
            let _guard = system_lock();
            // SAFETY:
            // Ownership: the calls neither take nor free the body or the
            // shape.
            // Lifetime: `id` is a body an entry of `prims` holds and `shape`
            // is the shape that entry owns; both live until `Drop` or the
            // next replace.
            // Threading: the physics thread holds `system_lock`, outside
            // `Update2`.
            // Bounds: the id is one this system issued, not an index, and
            // the mass is finite and positive.
            let volume = unsafe {
                if mass_volume > 0.0 {
                    mass_volume as f32
                } else {
                    JPH_Shape_GetVolume(shape)
                }
            };
            let mass = (volume * physical_density).max(MIN_DYNAMIC_MASS);
            // SAFETY: `write_body_mass` takes the body's write lock itself
            // and the scene holds the system lock; the mass is finite and
            // positive, as `SetBodyDensity`'s guard leaves it.
            unsafe {
                write_body_mass(self.system, id, shape, mass);
                // `WakeBody` (1370–1374): the body, when it is not waiting
                // for its first activation.
                if !pending {
                    JPH_BodyInterface_ActivateBody(self.bodies, id);
                }
            }
            mass
        };
        if let Some(held) = self.prims.get_mut(&local) {
            held.body_mass = mass;
        }
        self.note(format!(
            "Density user={local:X} stored={:08X} mass={:08X}",
            clamped.to_bits(),
            mass.to_bits()
        ));
        PrimSet::Applied
    }

    /// `JoltPrim.GravModifier` (`JoltPrim.cs` 1436–1447) on a placed part: a
    /// non-finite value is refused and the stored one stays, a finite one
    /// clamps to −1..=28, and an unchanged one runs nothing. A child stores
    /// the value and writes nothing, because the root's applies to the whole
    /// linkset; a root or a lone body writes `ScriptGravityFactor` to its
    /// body (`ApplyScriptGravity`, 1802–1808, `SetBodyGravityFactor`,
    /// `JoltPhysicsBackend.cs` 2782–2795) and wakes. A non-physical part
    /// stores the value and writes nothing.
    pub(crate) fn set_prim_gravity_modifier(&mut self, local: u32, value: f32) -> PrimSet {
        let Some(stored) = self.stored_actor(local) else {
            return PrimSet::Missing;
        };
        let Some(clamped) = crate::materials::modifier_set(value) else {
            self.note(format!(
                "GravModifier refused user={local:X} value={:08X}",
                value.to_bits()
            ));
            return PrimSet::Rejected;
        };
        if stored.gravity_modifier == clamped {
            return PrimSet::Unchanged;
        }
        // `_gravityModifier` on the part's actor, and the derived factor the
        // weld and a rebuild read (`JoltPrim.cs` 1813–1819).
        let scale = crate::gravity::GravityScale {
            max_linear: MAX_LINEAR_SPEED,
            step_rate: MAX_PHYSICS_STEP_RATE,
            gravity_length: self.settings.gravity_z.abs(),
        };
        let factor = crate::gravity::script_gravity_factor(stored.buoyancy, clamped, scale);
        let linked = match self.prims.get_mut(&local) {
            Some(held) => {
                held.actor.gravity_modifier = clamped;
                if let Some(part) = held.weld.as_mut() {
                    part.gravity_factor = factor;
                }
                false
            }
            None => {
                let Some(root) = self.linked_to.get(&local).copied() else {
                    return PrimSet::Missing;
                };
                let Some(held) = self.prims.get_mut(&root) else {
                    return PrimSet::Missing;
                };
                let Some(child) = held.children.iter_mut().find(|c| c.local == local) else {
                    return PrimSet::Missing;
                };
                child.actor.gravity_modifier = clamped;
                child.part.gravity_factor =
                    crate::gravity::script_gravity_factor(child.actor.buoyancy, clamped, scale);
                true
            }
        };
        self.note(format!(
            "GravModifier user={local:X} stored={:08X} factor={:08X}",
            clamped.to_bits(),
            factor.to_bits()
        ));
        if linked {
            // The root's applies to the linkset; the child's set writes
            // nothing (`JoltPrim.cs` 1445–1446).
            return PrimSet::Applied;
        }
        // `ApplyScriptGravity` (1802–1808): a non-physical part writes
        // nothing. The scene holds no vehicles, so the vehicle clause has no
        // input here.
        let Some(held) = self.prims.get(&local) else {
            return PrimSet::Applied;
        };
        if held.weld.is_none() {
            return PrimSet::Applied;
        }
        let id = held.id;
        let pending = held.pending;
        let _guard = system_lock();
        // SAFETY:
        // Ownership: the calls neither take nor free the body.
        // Lifetime: `id` is a body an entry of `prims` holds; `bodies` lives
        // until `Drop`.
        // Threading: the physics thread holds `system_lock`, outside `Update2`.
        // Bounds: the id is one this system issued, not an index, and the
        // factor is finite and clamped.
        unsafe {
            JPH_BodyInterface_SetGravityFactor(self.bodies, id, factor);
            // `WakeBody` (1370–1374): a changed gravity wakes the body, as
            // ubODE's changeBuoyancy does.
            if !pending {
                JPH_BodyInterface_ActivateBody(self.bodies, id);
            }
        }
        PrimSet::Applied
    }

    /// `SetContactMaterial` (`JoltPrim.cs` 1412–1432) for a placed part: the
    /// stored pair changes, the struck part's entry on its root's body takes
    /// it (`SetBodyPartMaterial`, `JoltPhysicsBackend.cs` 2661–2690; a lone
    /// body takes the material itself), the root wakes (`WakeBody`,
    /// 1370–1374), and what rests on a non-physical part wakes too
    /// (`WakeWhatRestsOn`, 1129–1137). An equal pair runs nothing, which is
    /// the early return at 1413–1415. The scene holds no vehicles, so the
    /// vehicle branch at 1420–1424 has no input, and selection is not modelled
    /// in this scene, so `MayWake`'s selected clause (1376) has none either.
    fn set_contact_material(&mut self, local: u32, friction: f32, restitution: f32) -> PrimSet {
        // The stored pair, the root that holds the body, and whether the
        // changed part is physical: a welded child always is.
        let (current, root, changed_physical) = match self.prims.get(&local) {
            Some(held) => (
                (held.actor.friction, held.actor.restitution),
                local,
                held.weld.is_some(),
            ),
            None => {
                let Some(root) = self.linked_to.get(&local).copied() else {
                    return PrimSet::Missing;
                };
                let placed = self
                    .prims
                    .get(&root)
                    .and_then(|held| held.children.iter().find(|c| c.local == local));
                let Some(child) = placed else {
                    return PrimSet::Missing;
                };
                ((child.actor.friction, child.actor.restitution), root, true)
            }
        };
        if current == (friction, restitution) {
            return PrimSet::Unchanged;
        }
        // `_friction` and `_restitution` on the part's actor, which a later
        // rebuild reads (`JoltPrim.cs` 2122–2124). The descriptor a toggle
        // re-cooks from carries them too: the pin keeps one material on the
        // one actor — its setters write `_friction` and `_restitution`
        // (1382–1432) and `CreateBodyInternal` reads them off the part
        // (579–580) — so an entry holding a placement-time pair beside the
        // actor's would recreate the body at a material the frame has already
        // replaced. A welded child's descriptor travels with its `delink`.
        if let Some(held) = self.prims.get_mut(&local) {
            held.actor.friction = friction;
            held.actor.restitution = restitution;
            if let Some(part) = held.weld.as_mut() {
                part.friction = friction;
                part.restitution = restitution;
            }
            held.prim.friction = friction;
            held.prim.restitution = restitution;
        } else if let Some(held) = self
            .linked_to
            .get(&local)
            .and_then(|root| self.prims.get_mut(root))
            && let Some(child) = held.children.iter_mut().find(|child| child.local == local)
        {
            child.actor.friction = friction;
            child.actor.restitution = restitution;
            child.part.friction = friction;
            child.part.restitution = restitution;
            child.prim.friction = friction;
            child.prim.restitution = restitution;
        }
        // The root's body, and the placed box a non-physical part wakes around.
        let Some(held) = self.prims.get(&root) else {
            return PrimSet::Applied;
        };
        let (id, pending, root_physical, place) =
            (held.id, held.pending, held.weld.is_some(), held.place);
        let _guard = system_lock();
        // SAFETY:
        // Ownership: the calls neither take nor free the body.
        // Lifetime: `id` is a body an entry of `prims` holds; `bodies` lives
        // until `Drop`.
        // Threading: the physics thread holds `system_lock`, outside `Update2`.
        // Bounds: the id is one this system issued, not an index.
        unsafe {
            if let Some(law) = self.sink.law()
                && !law.set_part_material(id, local, (friction, restitution))
            {
                JPH_BodyInterface_SetFriction(self.bodies, id, friction);
                JPH_BodyInterface_SetRestitution(self.bodies, id, restitution);
            }
            // `WakeBody` (1370–1374): the root, when it is physical and not
            // waiting for its first activation. `root_physical` is the weld
            // flag, and it is this body's live dynamic state: the recreate
            // toggle writes it together with the body it makes, `rebuild`
            // requires the weld and makes the body dynamic again, and holds
            // and position sets live on the step owner's world, a separate
            // native system — so `MayWake`'s selected clause (1376) has no
            // input here.
            if root_physical && !pending {
                JPH_BodyInterface_ActivateBody(self.bodies, id);
            }
            // `WakeWhatRestsOn` (1129–1137): only a non-physical part's new
            // surface is something else rests on. The query stops at the
            // scene's body table, which bounds the distinct dynamic bodies it
            // can return; the part's own body is static, so the layer filter
            // already leaves it out.
            if !changed_physical {
                let limit = self.settings.max_bodies as usize;
                let found = overlap_dynamic_bodies(
                    self.system,
                    place.center,
                    place.half,
                    place.rotation,
                    id,
                    false,
                    limit,
                );
                for body in found {
                    // SAFETY: the no-lock interface belongs to this idle
                    // system; the query above pinned no state the read needs.
                    let owner = JPH_BodyInterface_GetUserData(self.bodies, body);
                    let Some(found_local) = u32::try_from(owner).ok() else {
                        continue;
                    };
                    if found_local == local {
                        continue;
                    }
                    // `WakeAfterSupportMoved` (1140): the found prim's root,
                    // when it is physical and not pending.
                    let wake_root = self
                        .linked_to
                        .get(&found_local)
                        .copied()
                        .unwrap_or(found_local);
                    let Some(held) = self.prims.get(&wake_root) else {
                        continue;
                    };
                    if held.weld.is_some() && !held.pending {
                        JPH_BodyInterface_ActivateBody(self.bodies, held.id);
                    }
                }
            }
        }
        self.note(format!(
            "SetBodyPartMaterial user={local:X} friction={:08X} restitution={:08X}",
            friction.to_bits(),
            restitution.to_bits()
        ));
        PrimSet::Applied
    }

    /// The stored actor fields of a placed part or a welded child, for a
    /// setter's guard and equality check. `None` when no entry holds it.
    fn stored_actor(&self, local: u32) -> Option<ActorFields> {
        if let Some(held) = self.prims.get(&local) {
            return Some(held.actor);
        }
        let root = self.linked_to.get(&local)?;
        let held = self.prims.get(root)?;
        held.children
            .iter()
            .find(|child| child.local == local)
            .map(|child| child.actor)
    }

    /// What the recording replay reads back for one placed part
    /// (`FlagSnap.Read`'s counterpart, `RecordOracle.cs` 1017–1050): the
    /// native awake bit and gravity factor of the body the part's actor
    /// reads, the stored actor fields, the mass the backend holds, and the
    /// struck part's entry in the root's part-material table. A welded child
    /// has no body of its own, so its root's body names the awake and
    /// gravity reads and its mass is `None`.
    #[cfg(test)]
    pub(crate) fn prim_read(&self, local: u32) -> Option<PrimRead> {
        let (root, actor, mass) = if let Some(held) = self.prims.get(&local) {
            (local, held.actor, Some(held.body_mass))
        } else {
            let root = *self.linked_to.get(&local)?;
            let held = self.prims.get(&root)?;
            let child = held.children.iter().find(|c| c.local == local)?;
            (root, child.actor, None)
        };
        let id = self.prims.get(&root)?.id;
        let part = self.part_material(local);
        let _guard = system_lock();
        // SAFETY:
        // Ownership: the reads neither take nor free the body.
        // Lifetime: `id` is a body the entry holds; `bodies` lives until
        // `Drop`.
        // Threading: the physics thread holds `system_lock`, outside `Update2`.
        // Bounds: the id is one this system issued, not an index. A static
        // body has no motion properties, and the read answers 0 there, as
        // the backend's record does.
        let (active, gravity_factor) = unsafe {
            (
                JPH_BodyInterface_IsActive(self.bodies, id),
                JPH_BodyInterface_GetGravityFactor(self.bodies, id),
            )
        };
        drop(_guard);
        Some(PrimRead {
            active,
            mass,
            gravity_factor,
            friction: actor.friction,
            restitution: actor.restitution,
            sim_density: actor.sim_density,
            gravity_modifier: actor.gravity_modifier,
            buoyancy: actor.buoyancy,
            part,
        })
    }

    /// The struck part's entry in the root's part-material table
    /// (`JoltBodyRecord.PartFriction` and `PartRestitution`,
    /// `JoltPhysicsBackend.cs` 5507–5508): the compound's entry for this
    /// local id. `None` for a lone body, whose material is the body's, and
    /// for a part that is not placed.
    #[cfg(test)]
    fn part_material(&self, local: u32) -> Option<(f32, f32)> {
        let root = if self.prims.contains_key(&local) {
            local
        } else {
            *self.linked_to.get(&local)?
        };
        let id = self.prims.get(&root)?.id;
        self.sink.law()?.part_entry(id, local)
    }

    /// `RecreateBody` for one placed part (`JoltPrim.IsPhysical` 1168–1187,
    /// `RecreateBody` 1196–1221). A Static-born body has no MotionProperties
    /// and cannot be promoted (`SetBodyMotionType` throws), so the toggle
    /// recreates the body: the new shape is cooked first, the old body is
    /// removed, the new body is created from the carried pose and velocity,
    /// and the old shape is released last — "Transform + velocity carry
    /// over". The cook follows [`Self::place_prim`]'s selection, so a hollow
    /// part becomes its cells when physical and its triangle mesh when not.
    ///
    /// The carried pose is the old body's state as Jolt holds it, which is
    /// what Pin9's per-step drain wrote into `_position`/`_orientation`/
    /// `_velocity`/`_rotationalVelocity` before the toggle read them (the
    /// drain, `ApplyStepState` 678–727 at 717–721, and `CreateBodyInternal`
    /// 569–574). The
    /// rotation round trip is Pin9's too: the drain removes the axis
    /// correction (`Conjugate(_axisCorrection) * body`, 693) and
    /// `CreateBodyInternal` applies it again (`BodyOrientationOf`, 236–237).
    /// A toggle to physical creates a dynamic body — `IsPhysical` selects
    /// `Dynamic` outright (581) — at the actor's material: `dynamics`, the
    /// frame's read of the part, where the frame supplies one, else the
    /// actor's stored density, gravity modifier and buoyancy, as
    /// `CreateBodyInternal` reads `PhysicalDensity` and `ScriptGravityFactor`
    /// off the part (`JoltPrim.cs` 585, 592, 1311, 1813–1819) and the live
    /// setters write them without touching any descriptor (1292–1309,
    /// 1436–1447). A toggle to non-physical creates a static body: the
    /// backend gives a Static body no velocity, damping or gravity
    /// (`JoltPhysicsBackend.cs` `CreateBody`, the movable-only branch), so
    /// the carried velocity is dropped and its record mass is the zero a
    /// static body's record holds. Either way the entry follows the toggle:
    /// the actor stores what the frame supplied under the setters' own
    /// rules, the descriptor mirrors the actor, the wake box moves to the
    /// carried pose, and `body_mass` answers the new body — the pin's actor
    /// is the body's one store, and a recreate leaves nothing of the removed
    /// body's record behind (`JoltPrim.cs` 585 and 1291–1311).
    ///
    /// `dynamics` is the caller's read of the part's material; `None`
    /// rebuilds at what the actor holds. A welded root is not applied: its
    /// body is the compound, whose rebuild is P3.12b. Neither is a root or
    /// a child whose weld the next drain has not run yet — Pin9 has no
    /// pending-weld guard
    /// either (`RecreateBody` 1196–1221 recreates a marked root's body and
    /// `DrainDirtyLinksets` 2768–2784 then welds whatever is marked), and this
    /// row refuses because the toggle would write the `weld` the rebuild reads
    /// and take the part out of a compound it cannot rebuild. A part that is
    /// not placed, or whose flag did not change, is not applied either. Pin9
    /// leaves a prim whose new body could not be created bodyless; the scene
    /// drops the entry instead, as the weld sync does for a failed compound
    /// rebuild, and the next sync re-places it.
    pub(crate) fn set_prim_physical(
        &mut self,
        local: u32,
        physical: bool,
        dynamics: Option<PrimDynamics>,
    ) -> Result<PrimToggle, NativeError> {
        let untouched = || PrimToggle {
            applied: false,
            state: None,
            carried: None,
        };
        let (old_id, old_shape, stored_prim, mut actor, retained) = {
            let Some(held) = self.prims.get(&local) else {
                return Ok(untouched());
            };
            if !held.children.is_empty() {
                return Ok(untouched());
            }
            // A weld the drain has not run yet is the same compound one beat
            // earlier, for this part as a root or as a child. The toggle below
            // writes `held.weld`, which is what [`Self::rebuild`] reads to
            // decide whether there is a compound to rebuild, so a toggle in
            // this window would take the queued weld's part out of it for
            // good: the root's rebuild returns early and the sync never marks
            // it again, now that its `weld` is gone.
            if self
                .dirty_links
                .iter()
                .any(|entry| entry.root == local || entry.weld.contains(&local))
            {
                return Ok(untouched());
            }
            if held.prim.physical == physical {
                return Ok(untouched());
            }
            (held.id, held.shape, held.prim, held.actor, held.motion)
        };
        let (friction, restitution) = stored_prim.material();
        let gravity_z = self.settings.gravity_z;
        // The material the new dynamic body reads. Pin9's `CreateBodyInternal`
        // builds the body from the actor's own stored fields — `PhysicalDensity`
        // from `_simDensity` and `ScriptGravityFactor` from `_gravityModifier`
        // and `_buoyancy` (`JoltPrim.cs` 585, 592, 1311, 1813–1819) — and the
        // live setters write those fields and no descriptor (`JoltPrim.cs`
        // 1292–1309, 1436–1447). The caller's `dynamics` is the frame's read
        // of the part's material, the pin's setter calls that precede the
        // toggle, so it replaces what the actor holds wherever the setters'
        // rules accept it; the build below reads the actor either way, and a
        // toggle that supplies none rebuilds from what the actor already
        // holds. A part placed without a descriptor starts its actor at the
        // SOP defaults `AddToPhysics` hands over (`place_prim`'s
        // `ActorFields`: 1000, 1, 0), which is what the old fallback chain's
        // last resort was (`SceneObjectPart.cs` 5072–5076, `JoltPrim.cs`
        // 1294–1311).
        //
        // Where the frame supplies one, the actor stores it under the
        // setters' own rules — a finite density clamps to 1..=22587 and a
        // finite modifier to −1..=28, a non-finite one is refused and leaves
        // the stored field (`JoltPrim.cs` 1297, 1441) — so the write-back
        // below and a later setter's equality guard both compare against the
        // value the new body holds, and the build reads those same stored
        // fields.
        if let Some(supplied) = dynamics {
            if let Some(clamped) = crate::materials::density_set(supplied.density) {
                actor.sim_density = clamped;
            }
            if let Some(clamped) = crate::materials::modifier_set(supplied.gravity_modifier) {
                actor.gravity_modifier = clamped;
            }
            if supplied.buoyancy.is_finite() {
                actor.buoyancy = supplied.buoyancy;
            }
        }
        // The build reads the actor alone, as `CreateBodyInternal` reads the
        // part's own fields: the supplied material above has already landed
        // on the actor under the setters' rules, so a clamped supply builds
        // clamped and a refused one builds at what was stored. Reading the
        // supplied fields raw instead would build the body at
        // `PrimDynamics`' own fallbacks for a field the setter would have
        // refused — the unscaled `BODY_DEFAULT_DENSITY` where a non-finite
        // density was refused, modifier 1, buoyancy 0 — and the body, the
        // actor and the mirrored descriptor would then each hold a different
        // material.
        let (density, gravity_factor) = (
            actor.physical_density(),
            crate::gravity::script_gravity_factor(
                actor.buoyancy,
                actor.gravity_modifier,
                crate::gravity::GravityScale {
                    max_linear: MAX_LINEAR_SPEED,
                    step_rate: MAX_PHYSICS_STEP_RATE,
                    gravity_length: gravity_z.abs(),
                },
            ),
        );
        // `JoltPrim.BodyLayer` (`JoltPrim.cs` 241–245): a volume detector
        // wins over the phantom, the phantom over the physical layer.
        let layer = if stored_prim.sensor {
            LAYER_SENSOR
        } else if stored_prim.phantom {
            LAYER_PHANTOM
        } else if physical {
            LAYER_DYNAMIC
        } else {
            LAYER_STATIC
        };
        let (kind, size, _rotation, axis_correction) = Self::cook_inputs(&stored_prim);
        let cook = profile_cook(physical, stored_prim.convex, self.settings.two_sided_meshes);
        // `_pbs`'s shape fields and `_size`, which the weld's re-cook reads
        // (`MakeShapePrivate`, `JoltPrim.cs` 389–397). An analytic part has no
        // profile and never takes it.
        let profile = match stored_prim.shape {
            ScenePrimShape::Profile(profile) => Some(profile),
            _ => None,
        };
        let _guard = system_lock();
        // SAFETY:
        // Ownership: the old body and the old shape are each destroyed once —
        // the body by `RemoveAndDestroyBody`, the shape by `JPH_Shape_Destroy`
        // after the new body holds the new shape (`RecreateBody`'s order). On
        // a refused create the entry leaves `prims` and `destroy_held_shapes`
        // is the one destroy of what it holds. The new shape is owned here
        // until the entry stores it.
        // Lifetime: `bodies` lives until `Drop`. The cook's settings objects
        // are destroyed inside the cook before it returns. `pose` is a local
        // Jolt copies before the create returns.
        // Threading: the physics thread holds `system_lock`, outside `Update2`.
        // Bounds: the body count does not grow (one leaves before one is
        // made), so no admission is due; the carried pose comes from a live
        // body and the carried motion from the actor's retained fields — a
        // body read or the setter's finite guard — and both are finite. The
        // sizes are the stored part's, validated at placement, and a mesher
        // cook checks every triangle index.
        let (carried, state) = unsafe {
            // `CookOwnShape` first, while the old body is still in the scene.
            let (shape, mass_volume, hulls, cook_kind) = match kind {
                Some(analytic) => (
                    cook_analytic(analytic, size)?.0,
                    None,
                    1,
                    PrimCookKind::Analytic,
                ),
                None => {
                    let ScenePrimShape::Profile(profile) = stored_prim.shape else {
                        return Err(NativeError::Cook);
                    };
                    match ellipsoid::cook_profile(&profile, cook) {
                        Some(cooked) => (cooked.0, cooked.1, cooked.2, cooked.3),
                        None => (
                            cook_analytic(AnalyticKind::Box, size)?.0,
                            None,
                            1,
                            PrimCookKind::Analytic,
                        ),
                    }
                }
            };
            // As `place_prim`: a decorated shape is the scaled record the
            // cells cook builds over the unit cells compound, which is a shape
            // registered in its own right (`ScaledFromBase`, `JoltScene.cs`
            // 1512–1531), so the recreated part costs two live shapes and not
            // one when its cells cook scales. The read takes no reference.
            let scaled_base =
                oxijolt_sys::JPH_Shape_GetType(shape) == oxijolt_sys::JPH_ShapeType_Decorated;
            // The carried pose: the old body's transform, and the motion the
            // recreate puts on the new body. `CreateBodyInternal` hands the
            // actor's `_velocity`/`_rotationalVelocity` cache to the body it
            // makes (573–574), and the cache outlives the body: the drain
            // writes it from the dynamic bodies the step reports (678–727,
            // the write at 717–721) and never from a static or kinematic one
            // (the kinematic skip at 681–682), so the toggle to non-physical
            // left the removed body's motion in it, and `toggle-cells.txt`'s
            // static2 phase lines record it — the drained velocity `C0635D6E`
            // while the new static body's own velocity reads zero. The old
            // body's motion type is therefore the key, not the flag: a
            // dynamic old body's own reads are the cache a toggle carries,
            // and a static or kinematic one leaves the cache to the event
            // writes the entry retains. The flag cannot tell the two — a part
            // synced `physical: false` with a material is a dynamic body
            // already, because `place_prim` matches on the descriptor's
            // dynamics, and the recreate must carry its reads.
            let mut position = zero_vec();
            let mut rotation = identity_quat();
            let mut velocity = zero_vec();
            let mut angular = zero_vec();
            JPH_BodyInterface_GetPosition(self.bodies, old_id, &mut position);
            JPH_BodyInterface_GetRotation(self.bodies, old_id, &mut rotation);
            JPH_BodyInterface_GetLinearVelocity(self.bodies, old_id, &mut velocity);
            JPH_BodyInterface_GetAngularVelocity(self.bodies, old_id, &mut angular);
            let old_motion = JPH_BodyInterface_GetMotionType(self.bodies, old_id);
            let (carried_velocity, carried_angular) = if old_motion == JPH_MotionType_Dynamic {
                (
                    [velocity.x, velocity.y, velocity.z],
                    [angular.x, angular.y, angular.z],
                )
            } else {
                (retained.velocity, retained.angular)
            };
            let carried = CarriedPose {
                position: [position.x, position.y, position.z],
                velocity: carried_velocity,
                angular: carried_angular,
                rotation: [rotation.x, rotation.y, rotation.z, rotation.w],
            };
            // `RemoveBody`: the old body and its handle slot leave before the
            // new body is created (`JoltPrim.cs` 1214–1216), and its contact
            // record with it (`JoltPhysicsBackend.cs` 2241).
            JPH_BodyInterface_RemoveAndDestroyBody(self.bodies, old_id);
            self.release_handle(old_id);
            if let Some(law) = self.sink.law() {
                law.clear_parts(old_id);
            }
            self.retire_wants(old_id);
            // The rotation round trip the drain and `CreateBodyInternal`
            // make between them: the correction off, then on again.
            let prim_rotation =
                crate::analytic::numerics_multiply(conjugate(axis_correction), carried.rotation);
            let body_rotation = crate::analytic::numerics_multiply(axis_correction, prim_rotation);
            let pose = PosedStatic {
                position: vec3_of(carried.position),
                rotation: quat_of(body_rotation),
                friction,
                restitution,
                layer,
                user_data: u64::from(local),
                sensor: stored_prim.sensor,
                kinematic: false,
            };
            let mut weld = None;
            // `JoltBodyRecord.Mass`: what the new body is created with, and
            // the zero a static body's record holds — the backend computes a
            // mass only for a dynamic body (`JoltPhysicsBackend.cs`
            // `float mass = 0f`, 2113–2123 and 2150–2158).
            let mut new_mass = 0.0;
            let added = if physical {
                weld = Some(WeldPart {
                    position: carried.position,
                    prim_rotation,
                    axis: axis_correction,
                    // The body below is created with `body_rotation` =
                    // `BodyOrientationOf(prim_rotation)` (`JoltPrim.cs` 236–237,
                    // 572), so the correction it was created with is this one,
                    // and the next rebuild unwraps the body with it.
                    body_axis: axis_correction,
                    body_rotation,
                    linear: carried.velocity,
                    angular: carried.angular,
                    density,
                    mass_volume: mass_volume.filter(|v| *v > 0.0).unwrap_or(0.0),
                    profile,
                    scaled_base,
                    friction,
                    restitution,
                    gravity_factor,
                    layer,
                    sensor: stored_prim.sensor,
                });
                // As `place_prim`: `LoneMass` for a part with a mass volume,
                // else the cooked shape's volume times the density, and never
                // below `MIN_DYNAMIC_MASS` (`JoltPrim.cs` 586–588, 1322).
                let volume = match mass_volume {
                    Some(volume) if volume > 0.0 => volume as f32,
                    _ => JPH_Shape_GetVolume(shape),
                };
                new_mass = (volume * density).max(MIN_DYNAMIC_MASS);
                add_dynamic_posed(
                    self.bodies,
                    shape,
                    &pose,
                    new_mass,
                    gravity_factor,
                    [carried.velocity, carried.angular],
                )
            } else {
                add_posed_static(self.bodies, shape, &pose)
            };
            match added {
                Ok(id) => {
                    // `ReleaseShape(old)`: the old shape leaves after the new
                    // body holds the new one (`JoltPrim.cs` 1217–1218).
                    if !old_shape.is_null() {
                        JPH_Shape_Destroy(old_shape);
                    }
                    self.register_handle(id);
                    self.carry_wants(id);
                    let factor = mass_factor(shape, mass_volume.unwrap_or(0.0));
                    let mut position = zero_vec();
                    let mut rotation = identity_quat();
                    let mut velocity = zero_vec();
                    let mut angular = zero_vec();
                    JPH_BodyInterface_GetPosition(self.bodies, id, &mut position);
                    JPH_BodyInterface_GetRotation(self.bodies, id, &mut rotation);
                    JPH_BodyInterface_GetLinearVelocity(self.bodies, id, &mut velocity);
                    JPH_BodyInterface_GetAngularVelocity(self.bodies, id, &mut angular);
                    let state = PrimBodyState {
                        handle: self.handle_of(id),
                        layer: oxijolt_sys::JPH_BodyInterface_GetObjectLayer(self.bodies, id),
                        motion: JPH_BodyInterface_GetMotionType(self.bodies, id) as u32,
                        sensor: JPH_BodyInterface_IsSensor(self.bodies, id),
                        active: JPH_BodyInterface_IsActive(self.bodies, id),
                        position: [position.x, position.y, position.z],
                        velocity: [velocity.x, velocity.y, velocity.z],
                        angular: [angular.x, angular.y, angular.z],
                        rotation: [rotation.x, rotation.y, rotation.z, rotation.w],
                        kind: cook_kind,
                        hulls,
                        mass_volume_bits: mass_volume.map_or(0, f64::to_bits),
                        mass_factor_bits: factor.to_bits(),
                    };
                    if let Some(held) = self.prims.get_mut(&local) {
                        held.id = id;
                        held.shape = shape;
                        // `RegisterPendingActivation` for the dynamic body; a
                        // static one is never woken (`JoltPrim.cs` 632–640).
                        held.pending = physical;
                        held.weld = weld;
                        // The actor's motion follows the recreate: a toggle
                        // to physical rewrites the retained values the new
                        // body was born with (the same values, a no-op), and
                        // a toggle to non-physical stores the removed body's
                        // motion, which the next toggle to physical carries
                        // and the readout answers while the part is static
                        // (`JoltPrim.cs` 573–574, 717–721).
                        held.motion = RetainedMotion {
                            velocity: carried.velocity,
                            angular: carried.angular,
                        };
                        // The actor and the descriptor hold one material, as
                        // the pin's actor is the body's only store: the
                        // descriptor mirrors the actor the new body was built
                        // from, so a later setter's equality guard compares
                        // against the value the body holds and not against a
                        // placement a live set has moved on from
                        // (`JoltPrim.cs` 585, 592, 1292–1311, 1436–1447).
                        held.actor = actor;
                        held.prim = ScenePrim {
                            physical,
                            dynamics: Some(PrimDynamics {
                                density: actor.sim_density,
                                gravity_modifier: actor.gravity_modifier,
                                buoyancy: actor.buoyancy,
                            }),
                            ..stored_prim
                        };
                        // The wake box follows the part: the carried pose is
                        // where the toggle left it, and a static part's
                        // material setter wakes around the box
                        // (`JoltPrim.cs` 1129–1137). The size does not change
                        // with the flag, so the half extents stay.
                        held.place.center = carried.position;
                        held.place.rotation = prim_rotation;
                        // `GetBodyMass` reads the record the new body was
                        // created with (`JoltPhysicsBackend.cs` 2520–2523),
                        // so the cache answers the new body's mass and the
                        // zero of a static one, not the removed body's.
                        held.body_mass = new_mass;
                        held.cook = CookFacts {
                            kind: cook_kind,
                            hulls,
                            mass_volume,
                            mass_factor: factor,
                        };
                    }
                    (carried, state)
                }
                Err(error) => {
                    // The old body is already gone and the new one could not
                    // be made. Pin9 leaves the prim bodyless; the scene drops
                    // the entry, as the weld sync does for a failed compound
                    // rebuild, and the next sync re-places it.
                    JPH_Shape_Destroy(shape);
                    if let Some(held) = self.prims.remove(&local) {
                        Self::destroy_held_shapes(&held, &_guard);
                    }
                    self.note(format!(
                        "RecreateBody refused prim user={local:X} physical={physical}"
                    ));
                    return Err(error);
                }
            }
        };
        self.note(format!(
            "RecreateBody prim user={local:X} physical={physical} layer={layer} \
             handle={}",
            state.handle
        ));
        Ok(PrimToggle {
            applied: true,
            state: Some(state),
            carried: Some(carried),
        })
    }

    /// What one placed part's body reports now: its handle, layer, motion,
    /// sensor bit, pose and the cook facts its entry stores. `None` for an id
    /// that is not placed. The read is the recording's `TryGetBodyState`
    /// beside the actor's `_shapeKind`, `HullCount`, `_massVolume` and
    /// `_massFactor` (`JoltPrim.cs` 409–424).
    pub(crate) fn prim_body_state(&self, local: u32) -> Option<PrimBodyState> {
        let held = self.prims.get(&local)?;
        let _guard = system_lock();
        // SAFETY:
        // Ownership: the calls read the body; they neither take nor free it.
        // Lifetime: `held.id` is a body an entry of `prims` holds; `bodies`
        // lives until `Drop`.
        // Threading: the physics thread holds `system_lock`, outside `Update2`.
        // Bounds: the id is one this system issued, not an index; the
        // out-params are locals.
        unsafe {
            let mut position = zero_vec();
            let mut rotation = identity_quat();
            let mut velocity = zero_vec();
            let mut angular = zero_vec();
            JPH_BodyInterface_GetPosition(self.bodies, held.id, &mut position);
            JPH_BodyInterface_GetRotation(self.bodies, held.id, &mut rotation);
            JPH_BodyInterface_GetLinearVelocity(self.bodies, held.id, &mut velocity);
            JPH_BodyInterface_GetAngularVelocity(self.bodies, held.id, &mut angular);
            Some(PrimBodyState {
                handle: self.handle_of(held.id),
                layer: oxijolt_sys::JPH_BodyInterface_GetObjectLayer(self.bodies, held.id),
                motion: JPH_BodyInterface_GetMotionType(self.bodies, held.id) as u32,
                sensor: JPH_BodyInterface_IsSensor(self.bodies, held.id),
                active: JPH_BodyInterface_IsActive(self.bodies, held.id),
                position: [position.x, position.y, position.z],
                velocity: [velocity.x, velocity.y, velocity.z],
                angular: [angular.x, angular.y, angular.z],
                rotation: [rotation.x, rotation.y, rotation.z, rotation.w],
                kind: held.cook.kind,
                hulls: held.cook.hulls,
                mass_volume_bits: held.cook.mass_volume.map_or(0, f64::to_bits),
                mass_factor_bits: held.cook.mass_factor.to_bits(),
            })
        }
    }

    /// The mass one placed part's built body holds, read back from the backend
    /// ([`body_mass`]), or `None` for an id that is not placed and for a body
    /// that is not dynamic. This is the live-body counterpart of the pin's
    /// `JoltPrim.Mass` for a lone dynamic part (`JoltPrim.cs` 1228–1236),
    /// which reads the backend's creation-time record (`GetBodyMass`,
    /// `JoltPhysicsBackend.cs` 2518–2523); the record and the body agree
    /// because the create hands Jolt the mass it records
    /// (`JoltPhysicsBackend.cs` 2121–2123).
    pub(crate) fn prim_mass(&self, local: u32) -> Option<f32> {
        let held = self.prims.get(&local)?;
        let _guard = system_lock();
        // SAFETY:
        // Ownership: the calls read the body's motion properties; they neither
        // take nor free them.
        // Lifetime: `held.id` is a body an entry of `prims` holds; `system`
        // and `bodies` live until `Drop`.
        // Threading: the physics thread holds `system_lock`, outside `Update2`;
        // the body's own read lock serialises the motion-property read.
        // Bounds: the id is one this system issued, not an index.
        unsafe { body_mass(self.system, self.bodies, held.id) }
    }

    /// `RemovePrim` for a restored prim (`Destroy`, `JoltPrim.cs` 987–1011).
    /// A placed part's body leaves the scene with its shape. A welded root's
    /// children go with it: `Destroy` orphans them and the group's teardown
    /// removes them. A welded child, which has no body, leaves its root's
    /// list and marks the root in `dirty` for a rebuild without it
    /// (`UnlinkChild`, 1003–1005 and 2044–2055). An id that is not placed
    /// does nothing.
    fn remove_prim(&mut self, local: u32, dirty: &mut Vec<u32>) -> bool {
        let Some(held) = self.prims.remove(&local) else {
            return self.unlink_child(local, dirty);
        };
        if let Some(law) = self.sink.law() {
            law.clear_parts(held.id);
        }
        self.retire_wants(held.id);
        for child in &held.children {
            self.linked_to.remove(&child.local);
        }
        let _guard = system_lock();
        // SAFETY:
        // Ownership: the entry was just taken out of `prims`, so this is the
        // one destroy of its body, body first; `destroy_held_shapes` is the
        // one destroy of its shapes.
        // Lifetime: `bodies` lives until `Drop`, after this call.
        // Threading: the physics thread holds `system_lock`.
        // Bounds: the id is one this system issued, not an index.
        unsafe {
            JPH_BodyInterface_RemoveAndDestroyBody(self.bodies, held.id);
        }
        Self::destroy_held_shapes(&held, &_guard);
        self.release_handle(held.id);
        self.note(format!("RemoveBody prim user={local:X}"));
        true
    }

    /// `UnlinkChild` for a removed welded child: it leaves its root's list,
    /// its shape is released, and the root is marked. The root's compound
    /// keeps its own reference until the rebuild replaces it.
    fn unlink_child(&mut self, local: u32, dirty: &mut Vec<u32>) -> bool {
        let Some(root) = self.linked_to.remove(&local) else {
            return false;
        };
        let Some(held) = self.prims.get_mut(&root) else {
            return false;
        };
        let Some(index) = held.children.iter().position(|child| child.local == local) else {
            return false;
        };
        let child = held.children.remove(index);
        let _guard = system_lock();
        // SAFETY:
        // Ownership: the child left its root's list, so this is the one
        // release of the reference it held. The compound holds its own.
        // Lifetime: no entry points at the shape after this call.
        // Threading: the physics thread holds `system_lock`.
        // Bounds: the pointer is a shape this scene cooked.
        unsafe {
            JPH_Shape_Destroy(child.shape);
        }
        if !dirty.contains(&root) {
            dirty.push(root);
        }
        self.note(format!("UnlinkChild root={root:X} child={local:X}"));
        true
    }

    /// `JoltPrim.link` (`JoltPrim.cs` 1993–1996) and `LinkChild`
    /// (2028–2042): the child records its root and the root is marked dirty.
    /// The weld waits for the next drain, so until then the child keeps the
    /// body, the pose and the velocity it has, and the counts still show it.
    /// False for a part the scene does not hold, for a root that is gone, for
    /// a part or a root that is not dynamic, and for a part that is itself the
    /// root. A child the drain has welded is refused by the last of those but
    /// one: it left `prims` when it was welded, so it has no body of its own
    /// to give up, and a separate `linked_to` test for it was dead — the
    /// mutation that removed it left the refusal standing. `LinkChild` takes a
    /// child already in the list — it skips the add, sets `_linkRoot` again
    /// and marks the root again — so a repeated link before the drain is taken
    /// here too, and after it the scene refuses rather than rebuild the
    /// compound that is already there. A part that is itself a linkset root is
    /// refused too, which is this row's one deviation from Pin9: `link` takes it
    /// (1993–1996) and `RebuildCompoundNow` then puts the root's *own* shape in
    /// the new compound (2094–2118), so its compound and its own children stay
    /// registered with no `HeldPrim` pointing at them, the counts stop seeing
    /// them, and `linked_to` keeps naming a local that has left `prims` — a
    /// state the engine can neither read nor release. Core forms flat linksets
    /// (`child.link(root)` per child, 1991–1992) and no recording nests them, so
    /// nothing depends on the outcome and the refusal is recorded in
    /// [docs/found/Q142.md](../../../docs/found/Q142.md). The refusal sees the
    /// part at link time only; the drain re-checks it, because a part can grow
    /// a linkset of its own, or change its root, before the weld runs.
    pub(crate) fn link_prim(&mut self, child: u32, root: u32) -> bool {
        if child == root {
            return false;
        }
        let dynamic = self
            .prims
            .get(&child)
            .is_some_and(|held| held.weld.is_some())
            && self
                .prims
                .get(&root)
                .is_some_and(|held| held.weld.is_some());
        if !dynamic {
            return false;
        }
        // A child that is itself a root of a linkset of its own.
        let nested = self
            .prims
            .get(&child)
            .is_some_and(|held| !held.compound.is_null() || !held.children.is_empty());
        if nested {
            return false;
        }
        if let Some(held) = self.prims.get_mut(&child) {
            held.link_root = root;
        }
        self.mark_dirty(root, vec![child]);
        self.note(format!("LinkChild root={root:X} child={child:X}"));
        true
    }

    /// `JoltPrim.delink` (`JoltPrim.cs` 2001–2020): a welded child takes its
    /// own body where its root has carried it, moving as the root moved, and
    /// goes on at the velocity its point had — the root's linear velocity plus
    /// the cross of the root's spin and the part's offset from the root — with
    /// the root's spin (`DelinkSpinTests.cs` 24–66). The root leaves the child
    /// in its list (`UnlinkChild`, 2044–2055) and waits to be marked dirty, so
    /// the next drain releases its compound, and the part's new body is asleep
    /// until the drain after that (`RegisterPendingActivation`, 632–640).
    ///
    /// A child the drain has not welded yet cancels its pending link instead,
    /// as `delink` does in Pin9 for a part with `_linkRoot != null &&
    /// !_welded` (2003–2016): `_linkRoot` is cleared, `UnlinkChild` takes the
    /// part off `_linkChildren` and marks the root again (2044–2055), and the
    /// part keeps the body, pose and velocity it has, so the next rebuild
    /// leaves it the part with a body of its own it never stopped being.
    ///
    /// False for a part that is neither a welded child nor a pending one. The
    /// welded path refuses more: a root that is gone, a carry that is not a
    /// number, and a body the table will not admit — there the part stays
    /// welded and nothing is rebuilt, where Pin9 would leave it body-less.
    pub(crate) fn delink_prim(&mut self, local: u32) -> bool {
        // The pending child: `link` only recorded the membership and marked
        // the root, and the weld waits for the drain. Pin9's `delink` cancels
        // it there too (2003–2016): the part leaves the root's pending weld
        // list, its `link_root` goes back to itself, and the root stays
        // marked, as `UnlinkChild`'s `MarkLinksetDirty` leaves it, so the next
        // drain rebuilds the root without the part. No body is read or made
        // here, so this needs no `system_lock`.
        if !self.linked_to.contains_key(&local) {
            let Some(root) = self.prims.get(&local).map(|held| held.link_root) else {
                return false;
            };
            if root == local {
                return false;
            }
            if let Some(entry) = self.dirty_links.iter_mut().find(|entry| entry.root == root) {
                entry.weld.retain(|welded| *welded != local);
            }
            if let Some(held) = self.prims.get_mut(&local) {
                held.link_root = local;
            }
            self.note(format!("Delink pending child={local:X} root={root:X}"));
            return true;
        }
        // Held across the whole call, not only the body create: `current_part`
        // reads the root's body below, under the invariant `prim_state` and
        // `rebuild` hold it under, and the read must not race a step.
        let _guard = system_lock();
        let Some(root) = self.linked_to.get(&local).copied() else {
            return false;
        };
        // The root's actor fields now, the child's place on the object, and the
        // child's descriptor and cook facts, all copied out before the scene is
        // edited.
        let (root_part, offset, relative, shape, part, placed, cook, actor, mut place) =
            match self.prims.get(&root) {
                Some(held) => match self.current_part(held) {
                    Some(root_part) => {
                        let Some(child) = held.children.iter().find(|c| c.local == local) else {
                            return false;
                        };
                        (
                            root_part,
                            child.offset,
                            child.relative,
                            child.shape,
                            child.part,
                            child.prim,
                            child.cook,
                            child.actor,
                            child.place,
                        )
                    }
                    None => return false,
                },
                None => return false,
            };
        // `SyncFromLink` first, so the offset is the one the root carried the
        // part to (2008), then the carry (2010–2011).
        let (position, prim_rotation) = linked_pose(&root_part, offset, relative);
        let delta = [
            position[0] - root_part.position[0],
            position[1] - root_part.position[1],
            position[2] - root_part.position[2],
        ];
        let carry = crate::vehicle_math::cross(root_part.angular, delta);
        let linear = [
            root_part.linear[0] + carry[0],
            root_part.linear[1] + carry[1],
            root_part.linear[2] + carry[2],
        ];
        if !linear.iter().all(|value| value.is_finite()) || !part.density.is_finite() {
            return false;
        }
        if self.admit_body().is_err() {
            return false;
        }
        let mut moved = part;
        moved.position = position;
        moved.prim_rotation = prim_rotation;
        moved.body_rotation = crate::physical_limits::quaternion_mul(part.axis, prim_rotation);
        // The body below is created with `moved.body_rotation`, so the
        // correction it carries is the part's own.
        moved.body_axis = moved.axis;
        moved.linear = linear;
        moved.angular = root_part.angular;
        let pose = PosedStatic {
            position: vec3_of(position),
            rotation: quat_of(moved.body_rotation),
            friction: moved.friction,
            restitution: moved.restitution,
            layer: moved.layer,
            user_data: u64::from(local),
            sensor: moved.sensor,
            kinematic: false,
        };
        // SAFETY:
        // Ownership: the body is created here and its id goes into `prims` once
        // it exists. The shape's reference moves out of the root's child list
        // into the new entry, whose `remove_prim` and `Drop` are its one
        // destroy; the root's compound holds its own until the drain releases
        // it. The root's body and compound are left to that rebuild.
        // Lifetime: `bodies` lives until `Drop`. `pose` is a local Jolt copies
        // before the create returns, and the volume read fills a stack local.
        // Threading: the physics thread holds the `system_lock` taken at the
        // top of this function, outside `Update2`.
        // Bounds: `admit_body` keeps the stored bodies inside the configured
        // `MaxBodies` less the terrain slot. The shape is one this scene
        // cooked, the carry was checked finite, and the mass is clamped
        // positive.
        //
        // `CreateBodyInternal` gives the part back a body of its own shape:
        // `desc.Mass` 0 without a mass volume, so the backend takes the shape's
        // volume times the part's density (`JoltPrim.cs` 584–585,
        // `JoltPhysicsBackend.cs` 2192–2199). The shape keeps the density the
        // last weld gave it; only the body's mass is the part's own.
        let (id, mass) = match unsafe {
            let mass = (own_volume(shape, moved.mass_volume) * moved.density).max(MIN_DYNAMIC_MASS);
            add_dynamic_posed(
                self.bodies,
                shape,
                &pose,
                mass,
                moved.gravity_factor,
                [linear, root_part.angular],
            )
            .map(|id| (id, mass))
        } {
            Ok(pair) => pair,
            Err(_) => return false,
        };
        if let Some(held) = self.prims.get_mut(&root) {
            held.children.retain(|child| child.local != local);
        }
        self.linked_to.remove(&local);
        place.center = position;
        place.rotation = prim_rotation;
        // The descriptor the part was welded with, as its entry kept it: the
        // material the setter last gave it and its own root now, so a later
        // toggle re-cooks from the part and not from the compound. Its pose is
        // the placed one, as every entry's is; the body the part has now is
        // read off the body, not off the descriptor.
        let mut prim = placed;
        prim.friction = moved.friction;
        prim.restitution = moved.restitution;
        prim.link_root = local;
        self.prims.insert(
            local,
            HeldPrim {
                id,
                shape,
                axis: moved.axis,
                compound: std::ptr::null_mut(),
                body_mass: mass,
                children: Vec::new(),
                // Asleep until the drain wakes it, as a created body is.
                pending: true,
                weld: Some(moved),
                // The delinked part is dynamic from here, and a dynamic
                // part's answer is its body's, never the cache; the first
                // toggle to non-physical writes the removed body's into it.
                motion: RetainedMotion::default(),
                link_root: local,
                prim,
                cook,
                actor,
                place,
            },
        );
        self.register_handle(id);
        self.mark_dirty(root, Vec::new());
        self.note(format!(
            "Delink child={local:X} root={root:X} vel={} ang={}",
            fmt3(linear),
            fmt3(root_part.angular)
        ));
        true
    }

    /// `JoltPrim.RotationalVelocity`'s setter (`JoltPrim.cs` 1594–1605): a spin
    /// that is not a number is refused and leaves the last one; the part's
    /// cache takes the value, and a part with a live dynamic body is pushed
    /// through, so a script's spin reaches the body the engine steps. A welded
    /// child has no body: its cache takes the value and a `delink` overwrites
    /// it (2011). False for a local the scene does not hold.
    pub(crate) fn set_prim_angular(&mut self, local: u32, angular: [f32; 3]) -> bool {
        if !angular.iter().all(|value| value.is_finite()) {
            self.note(format!("SetAngularVelocity refused local={local:X}"));
            return false;
        }
        if let Some(root) = self.linked_to.get(&local).copied() {
            if let Some(held) = self.prims.get_mut(&root)
                && let Some(child) = held.children.iter_mut().find(|child| child.local == local)
            {
                child.part.angular = angular;
            }
            self.note(format!("SetAngularVelocity welded child={local:X}"));
            return true;
        }
        let Some(held) = self.prims.get_mut(&local) else {
            return false;
        };
        // `_rotationalVelocity`, which a later rebuild and a delink read. Only
        // a dynamic part has one, and only a dynamic body is pushed.
        let dynamic = held.weld.is_some();
        if let Some(part) = held.weld.as_mut() {
            part.angular = angular;
        }
        // The pin's field is the actor's alone and takes the value whatever
        // the part's kind; only the push is gated on `_isPhysical`
        // (`JoltPrim.cs` 1594–1605). For a part with no dynamic body this is
        // the retained motion a later toggle to physical carries onto the new
        // body — a spin set while static reaches the body when the part turns
        // physical again.
        held.motion.angular = angular;
        let id = held.id;
        let _guard = system_lock();
        // SAFETY:
        // Ownership: the call neither takes nor frees the body.
        // Lifetime: `id` is a body an entry of `prims` holds; `bodies` lives
        // until `Drop`, and `angular` is a local Jolt copies before returning.
        // Threading: the physics thread holds `system_lock`, outside `Update2`.
        // Bounds: the id is one this system issued, not an index, and the spin
        // was checked finite. A part with no dynamic body is not pushed, as
        // the setter's `_isPhysical` gate leaves it.
        unsafe {
            if dynamic {
                JPH_BodyInterface_SetAngularVelocity(self.bodies, id, &mut vec3_of(angular));
            }
        }
        self.note(format!(
            "SetAngularVelocity local={local:X} ang={}",
            fmt3(angular)
        ));
        true
    }

    /// Release every shape reference an entry that left `prims` holds: its
    /// compound, its own shape and each welded child's. `_lock` is the
    /// caller's `system_lock` guard.
    fn destroy_held_shapes(held: &HeldPrim, _lock: &MutexGuard<'static, ()>) {
        // SAFETY:
        // Ownership: the caller took `held` out of `prims`, and its body is
        // gone or was never made, so this is the one release of each
        // reference it holds. Null pointers are skipped.
        // Lifetime: nothing reads the pointers after this call.
        // Threading: the caller holds `system_lock` on the physics thread.
        // Bounds: each pointer is a shape this scene cooked or composed.
        unsafe {
            if !held.compound.is_null() {
                JPH_Shape_Destroy(held.compound);
            }
            if !held.shape.is_null() {
                JPH_Shape_Destroy(held.shape);
            }
            for child in &held.children {
                if !child.shape.is_null() {
                    JPH_Shape_Destroy(child.shape);
                }
            }
        }
    }

    /// A wood box. `dynamic` is false for the platform. The gravity factor is
    /// the script factor; a static box ignores it.
    pub(crate) fn add_wood_box(
        &mut self,
        half: [f32; 3],
        position: [f32; 3],
        dynamic: bool,
        gravity_factor: f32,
    ) -> Result<usize, NativeError> {
        self.admit_body()?;
        if !half.iter().all(|v| v.is_finite() && *v > 0.0)
            || !position.iter().all(|v| v.is_finite())
            || !gravity_factor.is_finite()
        {
            return Err(NativeError::Bounds);
        }
        let half_v = JPH_Vec3 {
            x: half[0],
            y: half[1],
            z: half[2],
        };
        let convex = convex_radius(half);
        #[cfg(test)]
        let mut recorded_mass = 0.0;
        let _guard = system_lock();
        // SAFETY: half extents are the caller's finite box, and the convex
        // radius is the clamped `CreateBoxShape` value. At most the configured
        // `MaxBodies` less the terrain slot are stored, the same table size
        // the system was created with. The physics thread holds the lock.
        // `Drop` removes the body and destroys the shape.
        let id = unsafe {
            let shape = JPH_BoxShape_Create(&half_v, convex);
            if shape.is_null() {
                return Err(NativeError::Cook);
            }
            let shape = shape.cast();
            let result = if dynamic {
                let volume = JPH_Shape_GetVolume(shape);
                let mass = (volume * SIM_DENSITY * DENSITY_SCALE).max(MIN_DYNAMIC_MASS);
                #[cfg(test)]
                {
                    recorded_mass = mass;
                }
                add_dynamic_box(
                    self.bodies,
                    shape,
                    JPH_Vec3 {
                        x: position[0],
                        y: position[1],
                        z: position[2],
                    },
                    mass,
                    gravity_factor,
                )
            } else {
                add_static_body(
                    self.bodies,
                    shape,
                    JPH_Vec3 {
                        x: position[0],
                        y: position[1],
                        z: position[2],
                    },
                    BOX_FRICTION,
                    BOX_RESTITUTION,
                    LAYER_STATIC,
                )
            };
            self.more_shapes.push(shape);
            result?
        };
        self.register_handle(id);
        self.carry_wants(id);
        self.more_bodies.push(HeldBody {
            id,
            dynamic,
            activated: false,
            #[cfg(test)]
            mass: recorded_mass,
        });
        Ok(self.more_bodies.len() - 1)
    }

    /// `JoltPrim.Mass` of a held dynamic box: the mass recorded when it was
    /// created (`GetBodyMass`, `JoltPhysicsBackend.cs` 2520-2523). `None` for
    /// a static box or an index past the held boxes.
    #[cfg(test)]
    pub(crate) fn more_mass(&self, index: usize) -> Option<f32> {
        self.more_bodies
            .get(index)
            .filter(|held| held.dynamic)
            .map(|held| held.mass)
    }

    /// Non-push `JoltPrim.AddForce` on a held dynamic box (`JoltPrim.cs`
    /// 2185-2192): the force is `force / LastTimeStep`, which OpenMetaverse
    /// computes as `force * (1 / last_step)`, and `ApplyForce`
    /// (`JoltPhysicsBackend.cs` 2800-2808) hands it to Jolt. Jolt wakes the
    /// body and applies the force through the next `Update2`. A static box,
    /// an unknown index, a non-finite force or a step that is not positive is
    /// refused.
    #[cfg(test)]
    pub(crate) fn add_force_more(
        &mut self,
        index: usize,
        force: [f32; 3],
        last_step: f32,
    ) -> Result<(), NativeError> {
        let held = self.more_bodies.get(index).ok_or(NativeError::Body)?;
        if !held.dynamic {
            return Err(NativeError::Body);
        }
        if !last_step.is_finite() || last_step <= 0.0 || !force.iter().all(|v| v.is_finite()) {
            return Err(NativeError::Bounds);
        }
        let factor = 1.0 / last_step;
        let mut applied = JPH_Vec3 {
            x: force[0] * factor,
            y: force[1] * factor,
            z: force[2] * factor,
        };
        if !applied.x.is_finite() || !applied.y.is_finite() || !applied.z.is_finite() {
            return Err(NativeError::Bounds);
        }
        let id = held.id;
        self.note(format!(
            "AddForce body={id:08X} force={}",
            fmt3([applied.x, applied.y, applied.z])
        ));
        let _guard = system_lock();
        // SAFETY:
        // Ownership: `id` is a dynamic body `CreateAndAddBody` returned for a
        // shape still held in `more_shapes`; the scene keeps it until `Drop`.
        // Lifetime: `applied` is a local that Jolt copies before returning.
        // Threading: the physics thread holds `system_lock`, so no `Update2`
        // or destroy runs during the call.
        // Bounds: one body id from this system and one finite vector.
        unsafe {
            oxijolt_sys::JPH_BodyInterface_AddForce(self.bodies, id, &mut applied);
        }
        Ok(())
    }

    /// A box the `scene-contacts` recording builds: `CreateBody` with the
    /// posed descriptor the contact scenario gives (`JoltPhysicsBackend.cs`
    /// 2058–2160, Pin9), plus the create-time `desc.WantsContactEvents`.
    ///
    /// `rotation` is XYZW and reaches the body as the given bits once its
    /// length is within the D156 tolerance, as [`unit_body_rotation`] keeps.
    /// `linear` and `angular` are the creation velocities, which do not wake
    /// the body. `wants` is the record's flag `PushContact` gates on, carried
    /// at create the way the recording's descriptor carries it
    /// (`JoltPhysicsBackend.cs` 2157, Pin9); the platform box is created
    /// with false, as a non-physical prim is.
    ///
    /// Returns the held index the other `more` methods take.
    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn add_scenario_box(
        &mut self,
        half: [f32; 3],
        position: [f32; 3],
        rotation: [f32; 4],
        dynamic: bool,
        gravity_factor: f32,
        linear: [f32; 3],
        angular: [f32; 3],
        wants: bool,
    ) -> Result<usize, NativeError> {
        self.admit_body()?;
        if !half.iter().all(|v| v.is_finite() && *v > 0.0)
            || !position.iter().all(|v| v.is_finite())
            || !gravity_factor.is_finite()
            || !linear.iter().chain(angular.iter()).all(|v| v.is_finite())
        {
            return Err(NativeError::Bounds);
        }
        let rotation = native_rotation(rotation).ok_or(NativeError::Bounds)?;
        let half_v = JPH_Vec3 {
            x: half[0],
            y: half[1],
            z: half[2],
        };
        let position_v = JPH_Vec3 {
            x: position[0],
            y: position[1],
            z: position[2],
        };
        let convex = convex_radius(half);
        let _guard = system_lock();
        // SAFETY: half extents are the caller's finite box, and the convex
        // radius is the clamped `CreateBoxShape` value. At most the configured
        // `MaxBodies` less the terrain slot are stored, the same table size
        // the system was created with. The physics thread holds the lock.
        // `Drop` removes the body and destroys the shape.
        let id = unsafe {
            let shape = JPH_BoxShape_Create(&half_v, convex);
            if shape.is_null() {
                return Err(NativeError::Cook);
            }
            let shape = shape.cast();
            let result = if dynamic {
                let volume = JPH_Shape_GetVolume(shape);
                let mass = (volume * SIM_DENSITY * DENSITY_SCALE).max(MIN_DYNAMIC_MASS);
                add_dynamic_posed(
                    self.bodies,
                    shape,
                    &PosedStatic {
                        position: position_v,
                        rotation,
                        friction: BOX_FRICTION,
                        restitution: BOX_RESTITUTION,
                        layer: LAYER_DYNAMIC,
                        user_data: 0,
                        sensor: false,
                        kinematic: false,
                    },
                    mass,
                    gravity_factor,
                    [linear, angular],
                )
            } else {
                add_static_body(
                    self.bodies,
                    shape,
                    position_v,
                    BOX_FRICTION,
                    BOX_RESTITUTION,
                    LAYER_STATIC,
                )
            };
            self.more_shapes.push(shape);
            result?
        };
        if let Some(law) = self.sink.law() {
            law.set_wants(id, wants);
        }
        self.register_handle(id);
        self.more_bodies.push(HeldBody {
            id,
            dynamic,
            activated: false,
            #[cfg(test)]
            mass: 0.0,
        });
        Ok(self.more_bodies.len() - 1)
    }

    /// The reports the updates since the last drain pushed, in push order,
    /// with the scene's handles resolved. A body the scene no longer holds
    /// reads handle 0, as `BodyId.Invalid` does. A drain past the ring cap
    /// counts `physics.contacts`.
    pub(crate) fn drain_contacts(&self) -> Vec<SceneContactReport> {
        // The region scene's sink is always the law; a foreign sink reports
        // no drain.
        let Some(law) = self.sink.law() else {
            return Vec::new();
        };
        let (reports, dropped) = law.drain_reports();
        if dropped > 0 {
            let observed = (CONTACT_RING_CAP as u64).saturating_add(dropped);
            ferroan_diag::drop_bound(
                ferroan_diag::PHYSICS_CONTACTS,
                ferroan_diag::Kind::Hard,
                CONTACT_RING_CAP as u64,
                observed,
                "physics.contacts",
            );
        }
        reports
            .into_iter()
            .map(|report| SceneContactReport {
                a: self.handle_of(report.a),
                b: self.handle_of(report.b),
                phase: if report.phase == PHASE_PERSIST {
                    SceneContactPhase::Persist
                } else {
                    SceneContactPhase::Begin
                },
                point: report.point,
                normal: report.normal,
                relative_speed: report.relative_speed,
                impulse: report.impulse,
            })
            .collect()
    }

    /// The scene handle of one Jolt body id, or 0 when the scene no longer
    /// holds the body.
    fn handle_of(&self, id: u32) -> u32 {
        self.handles.get(&id).copied().unwrap_or(0)
    }

    fn activate_more(&mut self) {
        let _guard = system_lock();
        // `DrainPendingActivation` (`JoltScene.cs` 2752–2760) wakes each
        // physical prim created since the last step.
        for held in self.prims.values_mut() {
            if !held.pending {
                continue;
            }
            // SAFETY: `held.id` is a dynamic body `CreateAndAddBody` returned
            // for a shape this entry still owns; `remove_prim` and `Drop` are
            // the only destroys. The physics thread holds the lock. The call
            // wakes that one body.
            unsafe {
                JPH_BodyInterface_ActivateBody(self.bodies, held.id);
            }
            held.pending = false;
        }
        for held in &mut self.more_bodies {
            if !held.dynamic || held.activated {
                continue;
            }
            // SAFETY: `held.id` is an id `CreateAndAddBody` returned for a
            // shape still stored in `more_shapes`. The physics thread holds
            // the lock. The call wakes that one body.
            unsafe {
                JPH_BodyInterface_ActivateBody(self.bodies, held.id);
            }
            held.activated = true;
        }
    }

    pub(crate) fn read_more(&self) -> Result<Vec<(SceneBodyState, bool)>, NativeError> {
        let _guard = system_lock();
        let mut out = Vec::with_capacity(self.more_bodies.len());
        for held in &self.more_bodies {
            if !held.dynamic {
                continue;
            }
            // SAFETY: `held.id` is live until `Drop`. The out-params are
            // locals. The physics thread holds the lock. `IsActive` reads
            // that one body.
            let (sample, active) = unsafe {
                let mut position = zero_vec();
                let mut rotation = identity_quat();
                let mut velocity = zero_vec();
                let mut angular = zero_vec();
                JPH_BodyInterface_GetPosition(self.bodies, held.id, &mut position);
                JPH_BodyInterface_GetRotation(self.bodies, held.id, &mut rotation);
                JPH_BodyInterface_GetLinearVelocity(self.bodies, held.id, &mut velocity);
                JPH_BodyInterface_GetAngularVelocity(self.bodies, held.id, &mut angular);
                let active = JPH_BodyInterface_IsActive(self.bodies, held.id);
                (
                    SceneBodyState {
                        active,
                        position: [position.x, position.y, position.z],
                        velocity: [velocity.x, velocity.y, velocity.z],
                        angular: [angular.x, angular.y, angular.z],
                        rotation: [rotation.x, rotation.y, rotation.z, rotation.w],
                    },
                    active,
                )
            };
            out.push((sample, active));
        }
        Ok(out)
    }

    /// Test read-out: every placed prim's body state in local-id order, the
    /// `read_more` sample for a restored part (`TryGetBodyState`'s reads,
    /// `JoltPhysicsBackend.cs` 2500–2523).
    #[cfg(test)]
    pub(crate) fn read_prims(&self) -> Result<Vec<(u32, SceneBodyState, bool)>, NativeError> {
        let _guard = system_lock();
        let mut out = Vec::with_capacity(self.prims.len());
        for (local, held) in &self.prims {
            // SAFETY:
            // Ownership: `held.id` is a body `CreateAndAddBody` returned for a
            // shape this entry still owns; `remove_prim` and `Drop` are the
            // only destroys, and neither runs while this holds the lock.
            // Lifetime: the out-params are locals Jolt fills before returning.
            // Threading: the physics thread holds `system_lock`, so no
            // `Update2` runs during the reads.
            // Bounds: `IsActive` and the getters read that one body of that
            // one system.
            let (state, active) = unsafe {
                let mut position = zero_vec();
                let mut rotation = identity_quat();
                let mut velocity = zero_vec();
                let mut angular = zero_vec();
                JPH_BodyInterface_GetPosition(self.bodies, held.id, &mut position);
                JPH_BodyInterface_GetRotation(self.bodies, held.id, &mut rotation);
                JPH_BodyInterface_GetLinearVelocity(self.bodies, held.id, &mut velocity);
                JPH_BodyInterface_GetAngularVelocity(self.bodies, held.id, &mut angular);
                let active = JPH_BodyInterface_IsActive(self.bodies, held.id);
                (
                    SceneBodyState {
                        active,
                        position: [position.x, position.y, position.z],
                        velocity: [velocity.x, velocity.y, velocity.z],
                        angular: [angular.x, angular.y, angular.z],
                        rotation: [rotation.x, rotation.y, rotation.z, rotation.w],
                    },
                    active,
                )
            };
            out.push((*local, state, active));
        }
        Ok(out)
    }

    /// Test read-out: a placed prim's cooked shape volume and the mass its
    /// dynamic body was created with — the `GetShapeVolume` and
    /// `GetBodyMass` reads (`JoltPhysicsBackend.cs` 2520–2523, 2693–2701) —
    /// and the Rust-side mirror of `JoltPrim.ShapeKind` and `HullCount`
    /// (`JoltPrim.cs` 178, 264–267): the joltc subtype of the part's own
    /// cooked shape and how many convex hulls it is made of, the compound's
    /// sub-shape count for a compound and one for every other cook, the law
    /// `_hullCount`'s initial value gives. `None` for a local that is not
    /// placed. A static or kinematic part's mass is the zero it was created
    /// with.
    #[cfg(test)]
    pub(crate) fn prim_cook(&self, local: u32) -> Option<PrimCook> {
        let held = self.prims.get(&local)?;
        let _guard = system_lock();
        // SAFETY:
        // Ownership: `held.shape` is live until `remove_prim` or `Drop`
        // replaces or destroys it; neither runs while this holds the lock.
        // Lifetime: the reads return copied scalars of the shape's own
        // fields. The compound cast reads the child count, which the cook
        // fixed before the shape was stored and nothing changes while the
        // entry owns it, and it runs only for the two compound subtypes,
        // where the cast is the shape's true type.
        // Threading: the physics thread holds `system_lock`.
        // Bounds: one shape of one system; `GetNumSubShapes` reads that one
        // compound's own count.
        let cooked = unsafe {
            let sub_type = oxijolt_sys::JPH_Shape_GetSubType(held.shape);
            let hulls = match sub_type {
                oxijolt_sys::JPH_ShapeSubType_StaticCompound
                | oxijolt_sys::JPH_ShapeSubType_MutableCompound => {
                    oxijolt_sys::JPH_CompoundShape_GetNumSubShapes(
                        held.shape.cast::<oxijolt_sys::JPH_CompoundShape>(),
                    )
                }
                _ => 1,
            };
            (JPH_Shape_GetVolume(held.shape), sub_type, hulls)
        };
        Some(PrimCook {
            volume: cooked.0,
            mass: held.body_mass,
            sub_type: cooked.1,
            hulls: cooked.2,
        })
    }

    /// One part's actor readouts, as [`ScenePrimState`] lists them. None for a
    /// local the scene does not hold.
    pub(crate) fn prim_state(&self, local: u32) -> Option<ScenePrimState> {
        let _guard = system_lock();
        // SAFETY:
        // Ownership: every read here neither takes nor frees a body or a
        // shape. Each pointer is one an entry of `prims` or a `WeldedChild`
        // holds until `Drop`, and each body id is one this system issued.
        // Lifetime: `bodies` and the shapes live until `Drop`; the out values
        // are stack locals Jolt fills before the call returns.
        // Threading: the physics thread holds `system_lock`, outside `Update2`,
        // so no step, weld or destroy runs during the reads.
        // Bounds: a shape pointer is one this scene cooked, and a null one is
        // read as a zero centre of mass, as an invalid shape is in the backend
        // (`JoltPhysicsBackend.cs` 2703–2711).
        unsafe {
            if let Some(root) = self.linked_to.get(&local).copied() {
                let held = self.prims.get(&root)?;
                let child = held.children.iter().find(|child| child.local == local)?;
                let part = self.current_part(held)?;
                let (position, rotation) = linked_pose(&part, child.offset, child.relative);
                return Some(ScenePrimState {
                    body: false,
                    welded: true,
                    position,
                    rotation,
                    velocity: child.part.linear,
                    angular: child.part.angular,
                    mass: own_mass(child.shape, &child.part),
                    body_mass: 0.0,
                    center_of_mass: own_center(child.shape, position, child.part.axis, rotation),
                });
            }
            let held = self.prims.get(&local)?;
            let (body_position, body, linear, angular) = body_state(self.bodies, held.id);
            // The part's fields with its body's state written over them, which
            // is what the drain leaves in the actor's cache.
            let part = held.weld.map(|part| {
                if held.pending {
                    part
                } else {
                    with_body(part, body_position, body, linear, angular)
                }
            });
            // `ApplyStepState` writes `_orientation = Conjugate(_axisCorrection)
            // × bodyRotation` (`JoltPrim.cs` 678–727) and skips a kinematic
            // body, so the correction is the part's own either way.
            let axis = held.axis;
            // The readout answers the actor's cache, and the cache is the body's
            // state once the drain has written it and the pose the body was
            // created with until then: `Position` and `Orientation` return
            // `_position` and `_orientation` (1046–1075), which the drain writes
            // from the body (717–721) and which placement, `SyncFromLink` and
            // the delink write from the pose the body is created with (225–228,
            // 1535–1536, 2010–2011). A part whose body has not been activated
            // and stepped yet — `pending` — therefore still holds the one it was
            // created with, and undoing a cylinder's axis correction is not
            // exact, so reading the body there would answer a rotation the
            // actor does not hold: one ULP off the identity for an upright
            // cylinder, and one ULP off the pose a `delink` gave the part back.
            // A dynamic part has been drained, so its cache is the body's and
            // the correction is undone here, from the entry's own copy. A
            // static part's body never moves and never drains: its answer is
            // the retained motion the toggle to non-physical left behind —
            // `toggle-cells.txt`'s static2 phase lines hold the drained
            // velocity `C0635D6E` while the new static body's own velocity
            // reads zero — and a kinematic part keeps the body read, because
            // the drain skips it (681–682) and Jolt holds the move's velocity
            // there, which is the speed a rider would take.
            let (position, rotation, linear, angular) = match part {
                Some(part) if held.pending => {
                    (part.position, part.prim_rotation, part.linear, part.angular)
                }
                _ => {
                    // The body's motion type is the key, not the descriptor's
                    // flag: a dynamic body's reads are the cache the drain
                    // writes (717–721), a kinematic one keeps its move's reads
                    // (the drain skips it, 681–682), and only a static body
                    // answers the retained motion. A part synced
                    // `physical: false` with a material is a dynamic body
                    // already — `place_prim` matches on the descriptor's
                    // dynamics — and its answer is the body's.
                    let (lin, ang) = if JPH_BodyInterface_GetMotionType(self.bodies, held.id)
                        == JPH_MotionType_Static
                    {
                        (held.motion.velocity, held.motion.angular)
                    } else {
                        (linear, angular)
                    };
                    (
                        body_position,
                        crate::physical_limits::quaternion_mul(conjugate(axis), body),
                        lin,
                        ang,
                    )
                }
            };
            let density = part.map_or(DEFAULT_PART_DENSITY, |part| part.density);
            let mass_volume = part.map_or(0.0, |part| part.mass_volume);
            // `OwnMass`: the volume the part weighs times its density.
            let own = (own_volume(held.shape, mass_volume) * density).max(MIN_DYNAMIC_MASS);
            let center = own_center(held.shape, position, axis, rotation);
            // `Mass`: the body's record for a lone dynamic part, its own for
            // every other (`JoltPrim.cs` 1232–1235).
            let lone = part.is_some() && held.compound.is_null() && held.link_root == local;
            // `CenterOfMass`: the whole linkset's for a compound root with
            // children (1463–1464), the part's own otherwise.
            let center_of_mass = match part {
                Some(part)
                    if !held.compound.is_null()
                        && held.link_root == local
                        && !held.children.is_empty() =>
                {
                    // `LinksetCenterOfMass` (1469–1481): the root's centre
                    // weighed by its own mass, then each part's added in link
                    // order, and the sum divided by the total — which
                    // OpenMetaverse does by multiplying by the reciprocal
                    // (`vehicle_math::div_scalar`).
                    let mut sum = crate::vehicle_math::mul(center, own);
                    let mut total = own;
                    for child in &held.children {
                        let (place, turn) = linked_pose(&part, child.offset, child.relative);
                        let mass = own_mass(child.shape, &child.part);
                        let child_center = own_center(child.shape, place, child.part.axis, turn);
                        sum = crate::vehicle_math::add(
                            sum,
                            crate::vehicle_math::mul(child_center, mass),
                        );
                        total += mass;
                    }
                    if total > 0.0 {
                        crate::vehicle_math::div_scalar(sum, total)
                    } else {
                        position
                    }
                }
                _ => center,
            };
            Some(ScenePrimState {
                body: true,
                welded: false,
                position,
                rotation,
                velocity: linear,
                angular,
                mass: if lone { held.body_mass } else { own },
                body_mass: held.body_mass,
                center_of_mass,
            })
        }
    }

    /// `GetShapeDensity` (`JoltPhysicsBackend.cs` 2744–2756) for the shape
    /// one part holds: a hull compound answers the density of its first
    /// hull — the pin reads `HullHandles[0]`, and the weld wrote every hull
    /// of a hull compound the one density (`JoltPrim.cs` 2125 through
    /// `JoltPhysicsBackend.cs` 2728–2735) — a convex shape answers its own,
    /// and every other shape answers zero, as the pin answers a record that
    /// is neither. A welded child answers the shape the weld holds for it.
    /// None for a local the scene does not hold; the pin answers `0f` for a
    /// record it does not know.
    ///
    /// The two lookups cannot disagree about a part the scene holds. A part
    /// `link` has recorded but the drain has not welded yet is *not* in
    /// `linked_to` — `link_prim` sets the part's own `link_root` and marks the
    /// root (`JoltPrim.cs` 1993–1996, 2028–2042), and `linked_to` is written
    /// only by [`Self::rebuild`], in the one iteration that also pushes the
    /// part into that root's `children`, under `&mut self` and the system lock.
    /// So a pending part answers through `prims` with the shape the cook left
    /// it, which is what the pin answers too: its `GetShapeDensity` reads the
    /// part's own `_shape`, and nothing re-cooks one until
    /// `RebuildCompoundNow` (2092–2095) runs. The replay reads both parts at
    /// that beat against the recording's beat-0 numbers
    /// (`a_cells_linkset_keeps_its_hole_densities_and_identities`), and a part
    /// that left the scene — removed through `UnlinkChild` (1003–1005,
    /// 2044–2055) or never placed — answers none.
    pub(crate) fn shape_density(&self, local: u32) -> Option<f32> {
        let _guard = system_lock();
        // SAFETY:
        // Ownership: the read takes no reference and frees nothing. Each
        // pointer is one an entry of `prims` or a `WeldedChild` holds until
        // `Drop`.
        // Lifetime: the shapes live until `Drop`; the out values are stack
        // locals Jolt fills before the call returns.
        // Threading: the physics thread holds `system_lock`, outside
        // `Update2`, so no step, weld or destroy runs during the reads.
        // Bounds: a shape pointer is one this scene cooked; a compound's
        // sub-shape count is its own and the read takes index zero only
        // when the count is above zero.
        unsafe {
            let shape = if let Some(root) = self.linked_to.get(&local).copied() {
                let held = self.prims.get(&root)?;
                let child = held.children.iter().find(|child| child.local == local)?;
                child.shape
            } else {
                let held = self.prims.get(&local)?;
                held.shape
            };
            Some(shape_density_of(shape))
        }
    }

    /// The two live counts `Run.Capacity` reports
    /// (`JoltPhysicsBackend.cs` 4995–4996). The terrain is one body and one
    /// registered shape once a heightfield is installed. A welded child's
    /// shape stays registered while it is welded, and its root's compound is
    /// one more, so a linkset of two parts costs four shapes and two bodies.
    /// A part whose shape is a scaled record costs one more: the unit cells
    /// compound it is scaled over is a shape the cook registered in its own
    /// right (`ScaledFromBase`, `JoltScene.cs` 1512–1531), which is why the
    /// recording's lone counts at two metres are four shapes and not three.
    pub(crate) fn scene_counts(&self) -> SceneCounts {
        let terrain = usize::from(self.terrain_body != INVALID_BODY);
        let mut shapes = terrain + self.more_shapes.len();
        for held in self.prims.values() {
            shapes += 1
                + usize::from(held.weld.is_some_and(|part| part.scaled_base))
                + usize::from(!held.compound.is_null())
                + held.children.len()
                + held
                    .children
                    .iter()
                    .filter(|child| child.part.scaled_base)
                    .count();
        }
        SceneCounts {
            bodies: terrain + self.prims.len() + self.more_bodies.len(),
            shapes,
        }
    }

    /// The root's actor fields now: the pose and velocity its body holds once
    /// that body has been activated, and the ones its last rebuild gave it
    /// before. The C# reads the same cache — drained once per simulate from
    /// the body (`ApplyStepState`, `JoltPrim.cs` 678–721), or the pose a
    /// rebuild created the body with. None for a part with no dynamic body.
    fn current_part(&self, held: &HeldPrim) -> Option<WeldPart> {
        let part = held.weld?;
        if held.pending {
            return Some(part);
        }
        // SAFETY:
        // Ownership: the reads neither take nor free the body.
        // Lifetime: `held.id` is the body this entry holds; `bodies` lives
        // until `Drop`. The out values are stack locals.
        // Threading: the caller holds `system_lock` on the physics thread,
        // outside `Update2`.
        // Bounds: the id is one this system issued, not an index.
        let (position, body, linear, angular) = unsafe { body_state(self.bodies, held.id) };
        Some(with_body(part, position, body, linear, angular))
    }

    /// A hit's struck child (`ResolveChildUserData`) and its body handle in
    /// place of the Jolt body id.
    fn resolve_hit(&self, hit: &mut SceneRayHit) {
        hit.child_user_data = self
            .sink
            .law()
            .map_or(0, |law| law.child_user_data(hit.body, hit.sub_shape));
        hit.body = self.handles.get(&hit.body).copied().unwrap_or(0);
    }

    /// `HandleTable.Add` for a new body, terrain included.
    fn register_handle(&mut self, id: u32) {
        let handle = self.slots.add();
        self.handles.insert(id, handle);
    }

    /// `HandleTable.Remove` for a body leaving the scene.
    fn release_handle(&mut self, id: u32) {
        if let Some(handle) = self.handles.remove(&id) {
            self.slots.remove(handle);
        }
    }

    /// The create-time carry of the body's contact record: C#'s `AddBody`
    /// writes the descriptor's `WantsContactEvents` into the record
    /// (`JoltPhysicsBackend.cs` 2157, 2168, Pin9), and `SetTerrain` creates
    /// the terrain's record the same way with false (4591). The value comes
    /// from the module's collision-subscription count (`JoltPrim.cs` 576),
    /// a later row; every create here carries false, as an unsubscribed
    /// prim's record carries false in C#.
    fn carry_wants(&self, body: u32) {
        if let Some(law) = self.sink.law() {
            law.set_wants(body, false);
        }
    }

    /// The destroy-time clear of the body's contact record: `RemoveBody`
    /// removes it (`JoltPhysicsBackend.cs` 2241, Pin9), and so does every
    /// destroy here that retires a body id — `remove_prim`, the weld sync
    /// and the compound rebuild — so a recycled id never inherits a stale
    /// flag.
    fn retire_wants(&self, body: u32) {
        if let Some(law) = self.sink.law() {
            law.clear_wants(body);
        }
    }

    /// `RayCast`. A non-finite input, a tiny direction, or a non-positive
    /// distance is no hit. The direction stored for Jolt has length
    /// `max_distance`.
    pub(crate) fn ray_cast(
        &mut self,
        origin: [f32; 3],
        direction: [f32; 3],
        max_distance: f32,
        filter: u32,
    ) -> Result<Option<SceneRayHit>, NativeError> {
        let Some(ray_dir) = ray_direction(origin, direction, max_distance) else {
            self.note(format!(
                "RayCast rejected origin={} dir={} max={:08X} filter={filter:08X}",
                fmt3(origin),
                fmt3(direction),
                max_distance.to_bits()
            ));
            return Ok(None);
        };
        self.note(format!(
            "RayCast origin={} dir={} ray_dir={} max={:08X} filter={filter:08X}",
            fmt3(origin),
            fmt3(direction),
            fmt_vec(ray_dir),
            max_distance.to_bits(),
        ));
        let _guard = system_lock();
        // SAFETY:
        // Ownership: the filter object is created for this call and destroyed
        // before the function returns. The query pointer belongs to `system`.
        // Lifetime: `ShouldCollide` runs only inside `CastRay`, and the filter
        // bits stay on this stack until the filter is destroyed.
        // Threading: the physics thread holds `system_lock` across the cast
        // and the normal read. The callback does not take that lock.
        // Bounds: one result struct. The normal read locks that one body.
        let hit = unsafe {
            cast_closest(
                self.system,
                self.bodies,
                origin,
                ray_dir,
                max_distance,
                filter,
            )?
        };
        let hit = hit.map(|mut hit| {
            self.resolve_hit(&mut hit);
            hit
        });
        match &hit {
            Some(hit) => self.note(format!("RayCast hit {}", fmt_hit(hit))),
            None => self.note("RayCast miss"),
        }
        Ok(hit)
    }

    /// `RayCastAll`. Settings are `new RayCastSettings()`: ignore back faces,
    /// and a convex shape is solid. Coincident hits on one body collapse.
    pub(crate) fn ray_cast_all(
        &mut self,
        origin: [f32; 3],
        direction: [f32; 3],
        max_distance: f32,
        filter: u32,
        hits: &mut [SceneRayHit],
    ) -> Result<usize, NativeError> {
        let Some(ray_dir) = ray_direction(origin, direction, max_distance) else {
            self.note(format!(
                "RayCastAll rejected origin={} dir={} max={:08X} filter={filter:08X}",
                fmt3(origin),
                fmt3(direction),
                max_distance.to_bits()
            ));
            return Ok(0);
        };
        self.note(format!(
            "RayCastAll origin={} dir={} ray_dir={} max={:08X} filter={filter:08X} cap={}",
            fmt3(origin),
            fmt3(direction),
            fmt_vec(ray_dir),
            max_distance.to_bits(),
            hits.len()
        ));
        let _guard = system_lock();
        // SAFETY: same ownership, lifetime, threading and bounds as `ray_cast`.
        // The collector writes at most [`RAY_COLLECT_CAP`] results into a
        // stack array, then this call copies the kept hits into `hits`.
        let n = unsafe {
            cast_all(
                self.system,
                self.bodies,
                origin,
                ray_dir,
                max_distance,
                filter,
                hits,
            )?
        };
        for hit in &mut hits[..n] {
            self.resolve_hit(hit);
        }
        self.note(format!("RayCastAll hits={n}"));
        Ok(n)
    }

    /// `RayCastLimited` with `RayCastBudget.None`
    /// (`JoltPhysicsBackend.RayCasts.cs` 222–224, 234–305, 316–341). A convex
    /// shape is not solid, so a ray that starts inside a box goes on to what
    /// lies beyond. The collector keeps the closest `hits.len()` hits, collapses
    /// coincident hits on one body, and stops Jolt past the furthest kept hit
    /// once it is full. Past `stop`, the cast is cut short and keeps nothing. Kept hits are sorted by fraction.
    pub(crate) fn ray_cast_limited(
        &mut self,
        origin: [f32; 3],
        direction: [f32; 3],
        max_distance: f32,
        stop: CastStop,
        hits: &mut [SceneRayHit],
    ) -> Result<LimitedCast, NativeError> {
        let filter = stop.filter;
        if hits.is_empty() || hits.len() > RAY_COLLECT_CAP {
            return Ok(LimitedCast::default());
        }
        let Some(ray_dir) = ray_direction(origin, direction, max_distance) else {
            self.note(format!(
                "RayCastLimited rejected origin={} dir={} max={:08X} filter={filter:08X}",
                fmt3(origin),
                fmt3(direction),
                max_distance.to_bits()
            ));
            return Ok(LimitedCast::default());
        };
        self.note(format!(
            "RayCastLimited origin={} dir={} ray_dir={} max={:08X} filter={filter:08X} want={}",
            fmt3(origin),
            fmt3(direction),
            fmt_vec(ray_dir),
            max_distance.to_bits(),
            hits.len()
        ));
        let _guard = system_lock();
        // `long start = clock.GetTimestamp()` and `start + (allowed - used)`
        // run after the lock is taken, so time spent waiting for it is not
        // charged to this cast.
        let started = std::time::Instant::now();
        let deadline = started.checked_add(stop.budget).unwrap_or(started);
        // SAFETY:
        // Ownership: the filter object is created for this call and destroyed
        // before it returns. The collector lives on this stack frame. The query
        // pointer belongs to `system`.
        // Lifetime: joltc calls `on_ray_limited` only inside `CastRay2`, before
        // this frame returns, and the filter bits stay on the stack until the
        // filter is destroyed.
        // Threading: the physics thread holds `system_lock` across the cast and
        // the normal reads. The callbacks run on this thread and take no lock.
        // Bounds: the collector writes at most `hits.len()` (at most
        // [`RAY_COLLECT_CAP`]) results into its fixed array, and this call
        // copies at most that many into `hits`.
        let cast = unsafe {
            cast_limited(
                self.system,
                self.bodies,
                origin,
                ray_dir,
                max_distance,
                Limits {
                    filter: stop.filter,
                    max_tested: stop.max_tested,
                    deadline,
                },
                hits,
            )?
        };
        for hit in &mut hits[..cast.kept] {
            self.resolve_hit(hit);
        }
        if cast.cut_short {
            self.note("RayCastLimited cut short");
        } else {
            self.note(format!("RayCastLimited hits={}", cast.kept));
        }
        Ok(cast)
    }

    /// One static analytic prim. The cylinder's body rotation is the quarter
    /// turn about X that sends Jolt's Y axis to Z. User data is the local id.
    pub(crate) fn add_analytic_static(
        &mut self,
        kind: AnalyticKind,
        size: [f32; 3],
        position: [f32; 3],
        user_data: u64,
    ) -> Result<(), NativeError> {
        self.admit_body()?;
        if !size.iter().all(|v| v.is_finite() && *v > 0.0)
            || !position.iter().all(|v| v.is_finite())
        {
            return Err(NativeError::Bounds);
        }
        let _guard = system_lock();
        // SAFETY:
        // Ownership: the cooked shape is stored in `more_shapes` and destroyed
        // in `Drop`. The body id is stored in `more_bodies` and removed first.
        // Lifetime: both live until `Drop`. The cylinder settings object is
        // destroyed in `cook_cylinder` before this returns.
        // Threading: the physics thread holds `system_lock`.
        // Bounds: `admit_body` keeps the stored bodies inside the configured
        // `MaxBodies` less the terrain slot, the table the system was created
        // with. Half extents are half the finite
        // size. The convex radius is the clamped `CreateBoxShape` /
        // `CreateCylinderShape` value.
        let id = unsafe {
            let (shape, rotation) = cook_analytic(kind, size)?;
            self.more_shapes.push(shape);
            add_posed_static(
                self.bodies,
                shape,
                &PosedStatic {
                    position: JPH_Vec3 {
                        x: position[0],
                        y: position[1],
                        z: position[2],
                    },
                    rotation,
                    friction: BOX_FRICTION,
                    restitution: BOX_RESTITUTION,
                    layer: LAYER_STATIC,
                    user_data,
                    sensor: false,
                    kinematic: false,
                },
            )?
        };
        self.register_handle(id);
        self.more_bodies.push(HeldBody {
            id,
            dynamic: false,
            activated: false,
            #[cfg(test)]
            mass: 0.0,
        });
        self.note(format!(
            "CreateBody static user={user_data:X} pos={} size={}",
            fmt3(position),
            fmt3(size)
        ));
        Ok(())
    }
}

impl Drop for RegionScene {
    fn drop(&mut self) {
        let _guard = system_lock();
        // SAFETY:
        // Ownership: each pointer was created for this value, and this is the
        // one destroy. Bodies are removed before shapes. The listener is
        // cleared before it is destroyed. The system destroy deletes the three
        // layer tables. Null pointers are skipped.
        // Lifetime: nothing reads the pointers after this call. The listener
        // is gone before the `sink` field drops, so no proc reads a freed sink.
        // Threading: `system_lock` is held. The drop runs on the physics thread
        // when the scene was created there; the lock still excludes another
        // create.
        // Bounds: the calls take those pointers, the drop body, the terrain
        // body, each extra body id and each restored prim's body and shape.
        // They do not index a layer.
        unsafe {
            if !self.bodies.is_null() {
                for held in self.prims.values() {
                    JPH_BodyInterface_RemoveAndDestroyBody(self.bodies, held.id);
                }
                for held in &self.more_bodies {
                    JPH_BodyInterface_RemoveAndDestroyBody(self.bodies, held.id);
                }
                if self.terrain_body != INVALID_BODY {
                    JPH_BodyInterface_RemoveAndDestroyBody(self.bodies, self.terrain_body);
                }
            }
            if !self.system.is_null() {
                JPH_PhysicsSystem_SetContactListener(self.system, std::ptr::null_mut());
            }
            if !self.listener.is_null() {
                JPH_ContactListener_Destroy(self.listener);
            }
            for shape in &self.more_shapes {
                if !shape.is_null() {
                    JPH_Shape_Destroy(*shape);
                }
            }
            for held in self.prims.values() {
                if !held.compound.is_null() {
                    JPH_Shape_Destroy(held.compound);
                }
                if !held.shape.is_null() {
                    JPH_Shape_Destroy(held.shape);
                }
                for child in &held.children {
                    if !child.shape.is_null() {
                        JPH_Shape_Destroy(child.shape);
                    }
                }
            }
            if !self.terrain_shape.is_null() {
                JPH_Shape_Destroy(self.terrain_shape);
            }
            if !self.terrain_inner.is_null() {
                JPH_Shape_Destroy(self.terrain_inner);
            }
            if !self.temp.is_null() {
                JPH_TempAllocator_Destroy(self.temp);
            }
            if !self.jobs.is_null() {
                JPH_JobSystem_Destroy(self.jobs);
            }
            if !self.system.is_null() {
                JPH_PhysicsSystem_Destroy(self.system);
            }
        }
    }
}

struct CreatedRegion {
    system: *mut JPH_PhysicsSystem,
    bodies: *mut JPH_BodyInterface,
    temp: *mut JPH_TempAllocator,
    jobs: *mut JPH_JobSystem,
    listener: *mut JPH_ContactListener,
    sink: Box<ContactSink>,
    deterministic: bool,
}

/// Builds the region system. The caller holds [`system_lock`] and has initialised Jolt.
unsafe fn create_region(
    job_threads: i32,
    scene: SceneSettings,
) -> Result<CreatedRegion, NativeError> {
    // SAFETY:
    // Ownership: the job system, three layer tables, physics system, scratch
    // allocator and contact listener are allocated here. On a null return the
    // objects still owned are destroyed before the error. The system takes the
    // three filter pointers. The listener's user data is the boxed
    // `ContactSink::Law`, which the caller stores in the scene.
    // Lifetime: `settings` and `physics` are locals. Create and the settings
    // setter copy out of them before they return. The sink box outlives the
    // listener: `Drop` clears and destroys the listener before the field drops.
    // Threading: the caller holds `system_lock` and has called `JPH_Init`.
    // `new_contact_listener` installs the one procs table once. The callbacks
    // run later, on a job thread inside `Update2`, and on this listener only
    // read the law's atomics.
    // Bounds: ten object layers and three broad-phase layers. Every map and
    // enable call uses a layer in `0..10` and a broad-phase layer in `0..3`.
    // Capacities are the non-zero region constants. `job_threads` is in 1..=4.
    let jobs = JPH_JobSystemThreadPool_Create(&JobSystemThreadPoolConfig {
        maxJobs: JOB_MAX,
        maxBarriers: JOB_BARRIERS,
        numThreads: job_threads,
    });
    if jobs.is_null() {
        return Err(NativeError::System);
    }
    let pair = JPH_ObjectLayerPairFilterTable_Create(REGION_LAYERS);
    if pair.is_null() {
        JPH_JobSystem_Destroy(jobs);
        return Err(NativeError::Layers);
    }
    for a in 0..REGION_LAYERS {
        for b in a..REGION_LAYERS {
            if should_collide(a, b) {
                JPH_ObjectLayerPairFilterTable_EnableCollision(pair, a, b);
            }
        }
    }
    let broad = JPH_BroadPhaseLayerInterfaceTable_Create(REGION_LAYERS, REGION_BROAD);
    if broad.is_null() {
        JPH_ObjectLayerPairFilter_Destroy(pair);
        JPH_JobSystem_Destroy(jobs);
        return Err(NativeError::Layers);
    }
    for layer in 0..REGION_LAYERS {
        JPH_BroadPhaseLayerInterfaceTable_MapObjectToBroadPhaseLayer(
            broad,
            layer,
            broad_phase(layer),
        );
    }
    let versus =
        JPH_ObjectVsBroadPhaseLayerFilterTable_Create(broad, REGION_BROAD, pair, REGION_LAYERS);
    if versus.is_null() {
        JPH_BroadPhaseLayerInterface_Destroy(broad);
        JPH_ObjectLayerPairFilter_Destroy(pair);
        JPH_JobSystem_Destroy(jobs);
        return Err(NativeError::Layers);
    }
    let settings = JPH_PhysicsSystemSettings {
        maxBodies: scene.max_bodies,
        numBodyMutexes: 0,
        maxBodyPairs: REGION_MAX_BODY_PAIRS,
        maxContactConstraints: REGION_MAX_CONTACT_CONSTRAINTS,
        _padding: 0,
        broadPhaseLayerInterface: broad,
        objectLayerPairFilter: pair,
        objectVsBroadPhaseLayerFilter: versus,
    };
    let system = JPH_PhysicsSystem_Create(&settings);
    if system.is_null() {
        JPH_ObjectVsBroadPhaseLayerFilter_Destroy(versus);
        JPH_BroadPhaseLayerInterface_Destroy(broad);
        JPH_ObjectLayerPairFilter_Destroy(pair);
        JPH_JobSystem_Destroy(jobs);
        return Err(NativeError::System);
    }
    let temp = JPH_TempAllocator_Create(SCRATCH_BYTES);
    if temp.is_null() {
        JPH_PhysicsSystem_Destroy(system);
        JPH_JobSystem_Destroy(jobs);
        return Err(NativeError::System);
    }
    let gravity = JPH_Vec3 {
        x: 0.0,
        y: 0.0,
        z: scene.gravity_z,
    };
    JPH_PhysicsSystem_SetGravity(system, &gravity);
    let mut physics = zero_physics_settings();
    JPH_PhysicsSystem_GetPhysicsSettings(system, &mut physics);
    if VELOCITY_STEPS > 0 {
        physics.numVelocitySteps = VELOCITY_STEPS;
    }
    if POSITION_STEPS > 0 {
        physics.numPositionSteps = POSITION_STEPS;
    }
    physics.speculativeContactDistance = SPECULATIVE_CONTACT_M;
    physics.pointVelocitySleepThreshold = SLEEP_VELOCITY;
    JPH_PhysicsSystem_SetPhysicsSettings(system, &mut physics);
    let deterministic = physics.deterministicSimulation;
    let slop = physics.penetrationSlop;
    let steps = physics.numPositionSteps.max(1);
    let mut kept = 1.0_f32;
    let base = 1.0 - physics.baumgarte;
    for _ in 0..steps {
        kept *= base;
    }
    let share = 1.0 - kept;
    let no_lock = oxijolt_sys::JPH_PhysicsSystem_GetBodyInterfaceNoLock(system);
    if no_lock.is_null() {
        JPH_TempAllocator_Destroy(temp);
        JPH_PhysicsSystem_Destroy(system);
        JPH_JobSystem_Destroy(jobs);
        return Err(NativeError::System);
    }
    let sink = Box::new(ContactSink::Law(ContactLaw::new(
        no_lock,
        scene.gravity_z,
        slop,
        share,
    )));
    let listener = new_contact_listener(&sink);
    if listener.is_null() {
        JPH_TempAllocator_Destroy(temp);
        JPH_PhysicsSystem_Destroy(system);
        JPH_JobSystem_Destroy(jobs);
        return Err(NativeError::System);
    }
    JPH_PhysicsSystem_SetContactListener(system, listener);
    let bodies = JPH_PhysicsSystem_GetBodyInterface(system);
    if bodies.is_null() {
        JPH_PhysicsSystem_SetContactListener(system, std::ptr::null_mut());
        JPH_ContactListener_Destroy(listener);
        JPH_TempAllocator_Destroy(temp);
        JPH_PhysicsSystem_Destroy(system);
        JPH_JobSystem_Destroy(jobs);
        return Err(NativeError::System);
    }
    Ok(CreatedRegion {
        system,
        bodies,
        temp,
        jobs,
        listener,
        sink,
        deterministic,
    })
}

/// `CreateHeightFieldShape`: row-reverse into a Y-up field, then the Z-up wrapper.
///
/// The caller holds [`system_lock`]. Both returned shapes have one owner ref.
unsafe fn cook_heightfield(
    field: &[f32],
    n: usize,
) -> Result<(*mut JPH_Shape, *mut JPH_Shape), NativeError> {
    if n < 3 || field.len() < n * n || n > 4097 {
        return Err(NativeError::Bounds);
    }
    let mut samples = vec![0.0_f32; n * n];
    for jy in 0..n {
        let src = (n - 1 - jy) * n;
        let dst = jy * n;
        samples[dst..dst + n].copy_from_slice(&field[src..src + n]);
    }
    let offset = zero_vec();
    let scale = JPH_Vec3 {
        x: 1.0,
        y: 1.0,
        z: 1.0,
    };
    let settings = JPH_HeightFieldShapeSettings_Create(
        samples.as_ptr(),
        &offset,
        &scale,
        n as u32,
        std::ptr::null(),
    );
    if settings.is_null() {
        return Err(NativeError::Cook);
    }
    let inner = JPH_HeightFieldShapeSettings_CreateShape(settings);
    JPH_ShapeSettings_Destroy(settings.cast());
    if inner.is_null() {
        return Err(NativeError::Cook);
    }
    let position = JPH_Vec3 {
        x: 0.0,
        y: (n - 1) as f32,
        z: 0.0,
    };
    let rotation = quarter_turn_x();
    let wrap_settings =
        JPH_RotatedTranslatedShapeSettings_Create2(&position, &rotation, inner.cast());
    if wrap_settings.is_null() {
        JPH_Shape_Destroy(inner.cast());
        return Err(NativeError::Cook);
    }
    let wrapper = JPH_RotatedTranslatedShapeSettings_CreateShape(wrap_settings);
    JPH_ShapeSettings_Destroy(wrap_settings.cast());
    if wrapper.is_null() {
        JPH_Shape_Destroy(inner.cast());
        return Err(NativeError::Cook);
    }
    Ok((wrapper.cast(), inner.cast()))
}

/// `CookAsHull` and `UseHullList` (`JoltPrim.cs` 253–262) for a profile
/// part: a physical PRIM part is cooked as the cells of its shape
/// (`CookPrimCells`), a physical CONVEX part as the one hull, and any other
/// part as its triangle mesh. Returns the cook asked for; the kind the
/// part's entry stores is what the cook made, which a cells cook that found
/// no usable candidate reports as its one hull (`ellipsoid::cook_profile`).
/// A profile part is never a mesh asset, so the hull-list path does not
/// apply here.
fn profile_cook(physical: bool, convex: bool, two_sided: bool) -> ellipsoid::ProfileCook {
    let shape_type = if convex { "convex" } else { "prim" };
    if crate::cook_select::use_hull_list(physical, shape_type) {
        ellipsoid::ProfileCook::Cells
    } else if crate::cook_select::cook_as_hull(physical, shape_type, false, false) {
        ellipsoid::ProfileCook::Hull
    } else {
        ellipsoid::ProfileCook::Mesh { two_sided }
    }
}

struct PosedStatic {
    position: JPH_Vec3,
    rotation: JPH_Quat,
    friction: f32,
    restitution: f32,
    layer: JPH_ObjectLayer,
    user_data: u64,
    /// `BodyDesc.IsSensor`: the body reports contacts but stops nothing
    /// (`JoltPhysicsBackend.cs` 2085).
    sensor: bool,
    /// A kinematic body instead of a static one: it is on a moving layer and
    /// nothing but its owner moves it.
    kinematic: bool,
}

unsafe fn add_static_body(
    bodies: *mut JPH_BodyInterface,
    shape: *mut JPH_Shape,
    position: JPH_Vec3,
    friction: f32,
    restitution: f32,
    layer: JPH_ObjectLayer,
) -> Result<JPH_BodyID, NativeError> {
    add_posed_static(
        bodies,
        shape,
        &PosedStatic {
            position,
            rotation: identity_quat(),
            friction,
            restitution,
            layer,
            user_data: 0,
            sensor: false,
            kinematic: false,
        },
    )
}

unsafe fn add_posed_static(
    bodies: *mut JPH_BodyInterface,
    shape: *mut JPH_Shape,
    pose: &PosedStatic,
) -> Result<JPH_BodyID, NativeError> {
    let settings = JPH_BodyCreationSettings_Create3(
        shape,
        &pose.position,
        &pose.rotation,
        if pose.kinematic {
            JPH_MotionType_Kinematic
        } else {
            JPH_MotionType_Static
        },
        pose.layer,
    );
    if settings.is_null() {
        return Err(NativeError::Body);
    }
    JPH_BodyCreationSettings_SetFriction(settings, pose.friction);
    JPH_BodyCreationSettings_SetRestitution(settings, pose.restitution);
    JPH_BodyCreationSettings_SetUserData(settings, pose.user_data);
    JPH_BodyCreationSettings_SetIsSensor(settings, pose.sensor);
    let id = JPH_BodyInterface_CreateAndAddBody(bodies, settings, JPH_Activation_DontActivate);
    JPH_BodyCreationSettings_Destroy(settings);
    if id == INVALID_BODY {
        Err(NativeError::Body)
    } else {
        Ok(id)
    }
}

/// `CreateSphereShape` and `CreateCylinderShape`, plus the box already used
/// by the drop. The cylinder keeps its convex radius.
unsafe fn cook_analytic(
    kind: AnalyticKind,
    size: [f32; 3],
) -> Result<(*mut JPH_Shape, JPH_Quat), NativeError> {
    let half = [size[0] * 0.5, size[1] * 0.5, size[2] * 0.5];
    match kind {
        AnalyticKind::Box => {
            let half_v = JPH_Vec3 {
                x: half[0],
                y: half[1],
                z: half[2],
            };
            let shape = JPH_BoxShape_Create(&half_v, convex_radius(half));
            if shape.is_null() {
                return Err(NativeError::Cook);
            }
            Ok((shape.cast(), identity_quat()))
        }
        AnalyticKind::Sphere => {
            let shape = JPH_SphereShape_Create(half[0].max(0.001));
            if shape.is_null() {
                return Err(NativeError::Cook);
            }
            Ok((shape.cast(), identity_quat()))
        }
        AnalyticKind::Cylinder => {
            let shape = cook_cylinder(half[2].max(0.001), half[0].max(0.001))?;
            Ok((shape, quarter_turn_x()))
        }
    }
}

/// `SetBodyMass`'s write (`JoltPhysicsBackend.cs` 2405–2425 and
/// `ApplyMassProperties` 2440–2447 without rotation locks): the shape's mass
/// properties scaled to `mass`, written into the body's motion properties
/// through a body write lock. False when the lock or the motion properties
/// are not there.
///
/// # Safety
/// The caller is the physics thread, outside `Update2`. `id` is a live
/// dynamic body of `system`, `shape` is its shape, and `mass` is finite and
/// positive.
unsafe fn write_body_mass(
    system: *mut JPH_PhysicsSystem,
    id: JPH_BodyID,
    shape: *const JPH_Shape,
    mass: f32,
) -> bool {
    let lock_iface = JPH_PhysicsSystem_GetBodyLockInterface(system);
    if lock_iface.is_null() {
        return false;
    }
    let mut held = JPH_BodyLockWrite {
        lockInterface: std::ptr::null(),
        mutex: std::ptr::null_mut(),
        body: std::ptr::null_mut(),
    };
    JPH_BodyLockInterface_LockWrite(lock_iface, id, &mut held);
    let mut applied = false;
    if !held.body.is_null() {
        let properties = JPH_Body_GetMotionProperties(held.body);
        if !properties.is_null() {
            let mut mp = std::mem::MaybeUninit::uninit();
            oxijolt_sys::JPH_Shape_GetMassProperties(shape, mp.as_mut_ptr());
            oxijolt_sys::JPH_MassProperties_ScaleToMass(mp.as_mut_ptr(), mass);
            let dofs = oxijolt_sys::JPH_MotionProperties_GetAllowedDOFs(properties);
            oxijolt_sys::JPH_MotionProperties_SetMassProperties(properties, dofs, mp.as_ptr());
            applied = true;
        }
    }
    JPH_BodyLockInterface_UnlockWrite(lock_iface, &mut held);
    applied
}

/// The mass the body holds, read back from the backend: Jolt keeps a dynamic
/// body's inverse mass in its motion properties (`mInvMass = 1.0f / mass`,
/// `MotionProperties.cpp` 32 of the joltc this crate links), so the reading is
/// `1.0 / inverse_mass`. `None` when the body is not dynamic — a static body
/// has no motion properties, and the pin's backend records no mass for one
/// either (`JoltPhysicsBackend.cs` 2080 and 2113–2158: `mass` is initialised
/// to 0 and only the dynamic branch computes it) — or when the lock, the body
/// or the properties are not there, or the inverse mass is not finite and
/// positive.
///
/// # Safety
/// The caller is the physics thread, outside `Update2`. `id` is a live body
/// of `system` and `bodies`: a dead or unassigned id fails the motion-type
/// read, and the read lock refuses it. The body and motion-property pointers
/// are borrowed only inside the lock and are not kept; the cast to a mutable
/// pointer reads through a non-const joltc entry point without writing.
unsafe fn body_mass(
    system: *mut JPH_PhysicsSystem,
    bodies: *mut JPH_BodyInterface,
    id: JPH_BodyID,
) -> Option<f32> {
    if JPH_BodyInterface_GetMotionType(bodies, id) != JPH_MotionType_Dynamic {
        return None;
    }
    let lock_iface = JPH_PhysicsSystem_GetBodyLockInterface(system);
    if lock_iface.is_null() {
        return None;
    }
    let mut held = JPH_BodyLockRead {
        lockInterface: std::ptr::null(),
        mutex: std::ptr::null_mut(),
        body: std::ptr::null(),
    };
    JPH_BodyLockInterface_LockRead(lock_iface, id, &mut held);
    let mut mass = None;
    if !held.body.is_null() {
        let properties = JPH_Body_GetMotionProperties(held.body.cast_mut());
        if !properties.is_null() {
            let inverse = JPH_MotionProperties_GetInverseMassUnchecked(properties);
            if inverse.is_finite() && inverse > 0.0 {
                mass = Some(1.0 / inverse);
            }
        }
    }
    JPH_BodyLockInterface_UnlockRead(lock_iface, &mut held);
    mass
}

fn vec3_of(v: [f32; 3]) -> JPH_Vec3 {
    JPH_Vec3 {
        x: v[0],
        y: v[1],
        z: v[2],
    }
}

fn quat_of(q: [f32; 4]) -> JPH_Quat {
    JPH_Quat {
        x: q[0],
        y: q[1],
        z: q[2],
        w: q[3],
    }
}

/// `SetShapeDensity` (`JoltPhysicsBackend.cs` 2721–2742) for the shapes the
/// region scene cooks: a convex shape (a box, sphere, cylinder or one hull)
/// takes the density, and a hull compound — the cells compound the pin's
/// `HullHandles` record names, and what a welded cut child's cells are
/// re-cooked into at the weld (`JoltPrim.cs` 2092–2125, `CookPrimCellsCopy`
/// `JoltScene.cs` 1463–1495) — gives every hull the density, as the pin's
/// hull-list path does. Any other shape is left at Jolt's default: the pin
/// leaves a scaled record, a decorated shape or a mesh shape alone, and a
/// scaled cells compound lands in the same no-op arm here. A part's own
/// shape is all this sees: the weld writes the parts' densities before it
/// builds the linkset's compound (2106, 2125, 2127), and that compound — the
/// one that carries the child user data — is the one the pin leaves alone
/// too (no hull list, and its type is not convex).
///
/// # Safety
/// The caller holds `system_lock` on the physics thread and owns a
/// reference to `shape`, which no body holds yet.
unsafe fn set_shape_density(shape: *mut JPH_Shape, density: f32) {
    if !density.is_finite() || density <= 0.0 {
        return;
    }
    match oxijolt_sys::JPH_Shape_GetType(shape) {
        oxijolt_sys::JPH_ShapeType_Convex => set_convex_density(shape, density),
        oxijolt_sys::JPH_ShapeType_Compound => {
            // SAFETY:
            // Ownership: the compound is a hull compound this scene cooked
            // and the part's entry holds until `Drop`. The walk takes no
            // reference and frees nothing; each sub-shape pointer belongs
            // to the compound and lives exactly as long as it does.
            // Lifetime: `shape` outlives the loop, and the out values are
            // stack locals Jolt fills before each call returns.
            // Threading: the caller holds `system_lock`, outside `Update2`,
            // so no step runs against these shapes.
            // Bounds: the count is the compound's own — one hull per cell,
            // which the cook bounded — and every index stays below it.
            let compound = shape.cast::<oxijolt_sys::JPH_CompoundShape>();
            let count = oxijolt_sys::JPH_CompoundShape_GetNumSubShapes(compound) as usize;
            for index in 0..count {
                let mut sub: *const JPH_Shape = std::ptr::null();
                let mut position = oxijolt_sys::JPH_Vec3 {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                };
                let mut rotation = oxijolt_sys::JPH_Quat {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                    w: 0.0,
                };
                let mut user_data = 0u32;
                oxijolt_sys::JPH_CompoundShape_GetSubShape(
                    compound,
                    index as u32,
                    &mut sub,
                    &mut position,
                    &mut rotation,
                    &mut user_data,
                );
                if !sub.is_null()
                    && oxijolt_sys::JPH_Shape_GetType(sub) == oxijolt_sys::JPH_ShapeType_Convex
                {
                    // The hulls are the compound's own: writing through the
                    // pointer it handed out sets the same densities the
                    // pin's `HullHandles` loop writes (2728–2735).
                    set_convex_density(sub.cast_mut(), density);
                }
            }
        }
        _ => {}
    }
}

/// `JPH_ConvexShape_SetDensity` behind the read-then-write guard the pin's
/// backend uses (`JoltPhysicsBackend.cs` 2731–2740).
///
/// # Safety
/// As for [`set_shape_density`], and `shape` is a live convex shape.
unsafe fn set_convex_density(shape: *mut JPH_Shape, density: f32) {
    let convex = shape.cast::<oxijolt_sys::JPH_ConvexShape>();
    if oxijolt_sys::JPH_ConvexShape_GetDensity(convex) != density {
        oxijolt_sys::JPH_ConvexShape_SetDensity(convex, density);
    }
}

/// The density read behind [`RegionScene::shape_density`]
/// (`JoltPhysicsBackend.cs` 2744–2756): a hull compound answers its first
/// hull — the pin reads `HullHandles[0]`, and every hull of a hull compound
/// carries the density the weld wrote — a convex shape its own, and any
/// other shape zero, as the pin answers a record that is neither.
///
/// # Safety
/// As for [`set_shape_density`], and `shape` is a shape this scene holds.
unsafe fn shape_density_of(shape: *mut JPH_Shape) -> f32 {
    match oxijolt_sys::JPH_Shape_GetType(shape) {
        oxijolt_sys::JPH_ShapeType_Convex => {
            oxijolt_sys::JPH_ConvexShape_GetDensity(shape.cast::<oxijolt_sys::JPH_ConvexShape>())
        }
        oxijolt_sys::JPH_ShapeType_Compound => {
            let compound = shape.cast::<oxijolt_sys::JPH_CompoundShape>();
            if oxijolt_sys::JPH_CompoundShape_GetNumSubShapes(compound) == 0 {
                return 0.0;
            }
            let mut sub: *const JPH_Shape = std::ptr::null();
            let mut position = oxijolt_sys::JPH_Vec3 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            };
            let mut rotation = oxijolt_sys::JPH_Quat {
                x: 0.0,
                y: 0.0,
                z: 0.0,
                w: 0.0,
            };
            let mut user_data = 0u32;
            oxijolt_sys::JPH_CompoundShape_GetSubShape(
                compound,
                0,
                &mut sub,
                &mut position,
                &mut rotation,
                &mut user_data,
            );
            if !sub.is_null()
                && oxijolt_sys::JPH_Shape_GetType(sub) == oxijolt_sys::JPH_ShapeType_Convex
            {
                oxijolt_sys::JPH_ConvexShape_GetDensity(sub.cast::<oxijolt_sys::JPH_ConvexShape>())
            } else {
                0.0
            }
        }
        _ => 0.0,
    }
}

/// `_massFactor`: the real volume over the cooked shape's for a part cooked
/// as cells, else 1 (`JoltPrim.cs` 424, `ShapeMassFactorOf` 1339–1343). The
/// volume is the `double` `_massVolume` keeps; Pin9 casts it to `float`
/// before dividing by the shape's `float` volume.
///
/// # Safety
/// As for [`set_shape_density`].
unsafe fn mass_factor(shape: *mut JPH_Shape, mass_volume: f64) -> f32 {
    if mass_volume <= 0.0 {
        return 1.0;
    }
    let cells = JPH_Shape_GetVolume(shape);
    if cells > 0.0 {
        (mass_volume as f32) / cells
    } else {
        1.0
    }
}

/// `NeedsOwnDensity` (`JoltPrim.cs` 382–385): a concave prim that weighs more
/// than [`OWN_DENSITY_MARGIN`] from its cells' volume is given a density of its
/// own in a linkset (`ShapeMassFactor`, 1334–1338), so in a linkset it takes a
/// shape of its own too. `_massFactor` is the cook's own reading of the shape
/// it left (`CookOwnShape`, 424), which is this: the weight over the shape's
/// volume, one when the cook weighed nothing.
///
/// # Safety
/// As for [`set_shape_density`].
unsafe fn needs_own_density(shape: *mut JPH_Shape, mass_volume: f64) -> bool {
    (mass_factor(shape, mass_volume) - 1.0).abs() > OWN_DENSITY_MARGIN
}

/// `MakeShapePrivate` (`JoltPrim.cs` 389–397), the weld's re-cook: a part that
/// may not share the shape the scene holds takes cells of its own at its own
/// size before its density is written into them (`RebuildCompoundNow` 2092–2095,
/// then 2106 and 2125).
///
/// The pin's first guard is `_module.IsSharedShape(_shape)`
/// (`JoltScene.cs` 1842–1846): only a shape its cache holds is given back and
/// re-cooked, because the density write would otherwise land on a record other
/// prims share. The port keeps no shared-shape cache — every part cooks its own
/// shape, which is the premise `docs/found/Q143.md` records — so the record a
/// shared cook leaves a part is the one that can only be this part's: the
/// scaled shape over the unit cells, a decorated type. Anything else (the unit
/// compound at one metre, the one hull a cook fell back to, a box, a mesh) is
/// already the part's own, and a density write on it is what the pin's
/// `HullHandles` and convex paths do anyway.
///
/// `may_share` is the caller's `MayShareShape` (378–380) for this part: a root
/// with children is `!NeedsOwnDensity`, a child is its own density equal to the
/// root's and `!NeedsOwnDensity`. The third guard is `!_shape.IsValid`, which
/// the caller's own shape always is.
///
/// Returns the part's shape, its `_massVolume`, and whether the shape it comes
/// back with is a scaled record over a unit compound (the part then costs two
/// live shapes, as [`WeldPart::scaled_base`] says). A part that may share, or
/// whose shape is not the shared cook's, comes back unchanged. A re-cook that
/// gives nothing — the rings, the split search or a hull failed — leaves the
/// part on the shape it has, as the pin's own `catch` around the rebuild leaves
/// the prim alone; the density write then lands on whatever the shape takes,
/// which for a decorated record is nothing.
///
/// # Safety
/// The caller holds `system_lock` on the physics thread, owns `shape`, and no
/// body holds it: the weld drops every part's body before it re-cooks
/// (`RebuildCompoundNow` 2088–2095). The re-cook destroys `shape` exactly once,
/// after the new one exists, and the new compound takes its own reference to
/// each hull it is built from; the unit compound the destroyed scaled record
/// held goes with it, the scaled record holding the only reference left.
/// `profile` is the part's own `_pbs` fields and `_size`; the cook bounds the
/// cells by [`crate::hull_cells::MAX_CELLS`] and every point by the ring
/// generator, and each is finite and positive.
unsafe fn make_shape_private(
    shape: *mut JPH_Shape,
    mass_volume: f64,
    scaled_base: bool,
    may_share: bool,
    profile: Option<&ProfilePrim>,
) -> (*mut JPH_Shape, f64, bool) {
    if may_share {
        return (shape, mass_volume, scaled_base);
    }
    if oxijolt_sys::JPH_Shape_GetType(shape) != oxijolt_sys::JPH_ShapeType_Decorated {
        return (shape, mass_volume, scaled_base);
    }
    let Some(profile) = profile else {
        return (shape, mass_volume, scaled_base);
    };
    // `CookOwnShape` (409–427) with `share: MayShareShape`, which the caller
    // has just said is false: the cells copy at the part's own size. Its weight
    // is the basis's unit weight times the size's product (1493), the same
    // value the shared entry was registered with (1445), so a part that takes
    // this keeps its cook's identity; an untrusted mesh weighs nothing either
    // way, which is the `0` the actor stores.
    let Some((own, mass)) = ellipsoid::cook_cells_copy(profile, profile.size) else {
        return (shape, mass_volume, scaled_base);
    };
    JPH_Shape_Destroy(shape);
    // The cells copy is a compound of hulls at the part's own size, never a
    // scaled record, so the part now costs one live shape.
    (own, mass.unwrap_or(0.0), false)
}

/// `OwnVolume` (`JoltPrim.cs` 1320): the `double` `_massVolume` cast to
/// `float` when it is positive, else the cooked shape's volume.
///
/// # Safety
/// As for [`set_shape_density`].
unsafe fn own_volume(shape: *mut JPH_Shape, mass_volume: f64) -> f32 {
    if mass_volume > 0.0 {
        mass_volume as f32
    } else {
        JPH_Shape_GetVolume(shape)
    }
}

/// `OwnMass`'s reading of one part (`JoltPrim.cs` 1250–1285 and 1488): the
/// volume it weighs times its density, at least `MIN_DYNAMIC_MASS`.
///
/// # Safety
/// As for [`own_volume`].
unsafe fn own_mass(shape: *mut JPH_Shape, part: &WeldPart) -> f32 {
    (own_volume(shape, part.mass_volume) * part.density).max(MIN_DYNAMIC_MASS)
}

/// `OwnCenterOfMass`'s reading of one part (`JoltPrim.cs` 1485–1502): its
/// place with its own shape's centre of mass turned into the region by the
/// part's axis correction and prim rotation, as `GetShapeCenterOfMass` gives
/// the centre in the shape's frame (`JoltPhysicsBackend.cs` 2703–2711).
///
/// # Safety
/// As for [`own_volume`].
unsafe fn own_center(
    shape: *mut JPH_Shape,
    position: [f32; 3],
    axis: [f32; 4],
    prim_rotation: [f32; 4],
) -> [f32; 3] {
    let mut com = zero_vec();
    JPH_Shape_GetCenterOfMass(shape, &mut com);
    let turn = crate::physical_limits::quaternion_mul(axis, prim_rotation);
    let turned = crate::physical_limits::transform([com.x, com.y, com.z], turn);
    [
        position[0] + turned[0],
        position[1] + turned[1],
        position[2] + turned[2],
    ]
}

/// The part's fields with a body's pose and velocity written over the ones it
/// was created or rebuilt with, as the drain writes the actor's cache
/// (`ApplyStepState`, `JoltPrim.cs` 693–721): the prim rotation is the body's
/// with the axis correction undone.
fn with_body(
    mut part: WeldPart,
    position: [f32; 3],
    body: [f32; 4],
    linear: [f32; 3],
    angular: [f32; 3],
) -> WeldPart {
    part.position = position;
    part.prim_rotation = crate::physical_limits::quaternion_mul(conjugate(part.axis), body);
    part.body_rotation = crate::physical_limits::quaternion_mul(part.axis, part.prim_rotation);
    part.linear = linear;
    part.angular = angular;
    part
}

/// The pose and velocity a body holds now, in the order the drain reads them.
///
/// # Safety
/// The caller is the physics thread holding `system_lock`, outside `Update2`.
/// `id` is a live body of `bodies`, which lives until `Drop`. The reads neither
/// take nor free the body, and the id is one this system issued, not an index.
unsafe fn body_state(
    bodies: *mut JPH_BodyInterface,
    id: JPH_BodyID,
) -> ([f32; 3], [f32; 4], [f32; 3], [f32; 3]) {
    let mut position = zero_vec();
    let mut rotation = identity_quat();
    let mut linear = zero_vec();
    let mut angular = zero_vec();
    JPH_BodyInterface_GetPosition(bodies, id, &mut position);
    JPH_BodyInterface_GetRotation(bodies, id, &mut rotation);
    JPH_BodyInterface_GetLinearVelocity(bodies, id, &mut linear);
    JPH_BodyInterface_GetAngularVelocity(bodies, id, &mut angular);
    (
        [position.x, position.y, position.z],
        [rotation.x, rotation.y, rotation.z, rotation.w],
        [linear.x, linear.y, linear.z],
        [angular.x, angular.y, angular.z],
    )
}

/// `CreateCompoundShape` with the kids `RebuildCompoundNow` lays out
/// (`JoltPrim.cs` 2083–2110, `JoltPhysicsBackend.cs` 1792–1831): the root's
/// shape at the origin with the root's local id, then each child's shape at
/// its offset from the root turned into the root body's frame
/// (`Vector3.Transform(dWorld, invRoot)`), turned by
/// `Multiply(invRoot, childBody)`, with its local id. Null when Jolt refuses
/// the compound.
///
/// # Safety
/// The caller holds `system_lock` on the physics thread and owns a
/// reference to every shape. `children` is not empty.
unsafe fn build_compound(
    root: u32,
    root_shape: *mut JPH_Shape,
    root_part: &WeldPart,
    children: &[WeldedChild],
) -> Option<*mut JPH_Shape> {
    let inv_root = conjugate(root_part.body_rotation);
    let settings = oxijolt_sys::JPH_StaticCompoundShapeSettings_Create();
    if settings.is_null() {
        return None;
    }
    oxijolt_sys::JPH_CompoundShapeSettings_AddShape2(
        settings.cast(),
        &zero_vec(),
        &identity_quat(),
        root_shape,
        root,
    );
    for child in children {
        let part = &child.part;
        let world = [
            part.position[0] - root_part.position[0],
            part.position[1] - root_part.position[1],
            part.position[2] - root_part.position[2],
        ];
        let offset = crate::physical_limits::transform(world, inv_root);
        let turn = crate::physical_limits::quaternion_mul(inv_root, part.body_rotation);
        oxijolt_sys::JPH_CompoundShapeSettings_AddShape2(
            settings.cast(),
            &vec3_of(offset),
            &quat_of(turn),
            child.shape,
            child.local,
        );
    }
    let compound = oxijolt_sys::JPH_StaticCompoundShape_Create(settings);
    JPH_ShapeSettings_Destroy(settings.cast());
    (!compound.is_null()).then(|| compound.cast())
}

/// `Quaternion.Conjugate`.
fn conjugate(q: [f32; 4]) -> [f32; 4] {
    [-q[0], -q[1], -q[2], q[3]]
}

/// `System.Numerics.Quaternion.Normalize` on .NET 10 x64: each component
/// over the square root of the dot product, summed in pairs as the
/// vectorised `Vector128.Dot` adds its lanes.
fn numerics_normalize(q: [f32; 4]) -> [f32; 4] {
    let dot = (q[0] * q[0] + q[1] * q[1]) + (q[2] * q[2] + q[3] * q[3]);
    let length = dot.sqrt();
    q.map(|v| v / length)
}

/// `LinkOffsetOf` (`JoltPrim.cs` 1540–1546): a child's offset and rotation
/// on its object, from its root's pose now.
fn link_offset_of(root: &WeldPart, position: [f32; 3], rotation: [f32; 4]) -> ([f32; 3], [f32; 4]) {
    let inv = conjugate(numerics_normalize(root.prim_rotation));
    let delta = [
        position[0] - root.position[0],
        position[1] - root.position[1],
        position[2] - root.position[2],
    ];
    let offset = crate::physical_limits::transform(delta, inv);
    let relative = numerics_normalize(crate::physical_limits::quaternion_mul(
        inv,
        numerics_normalize(rotation),
    ));
    (offset, relative)
}

/// `LinkedPose` (`JoltPrim.cs` 1521–1527): a welded child's region position
/// and prim rotation, its root's pose with its offset.
fn linked_pose(root: &WeldPart, offset: [f32; 3], relative: [f32; 4]) -> ([f32; 3], [f32; 4]) {
    let root_rotation = numerics_normalize(root.prim_rotation);
    let turned = crate::physical_limits::transform(offset, root_rotation);
    let position = [
        root.position[0] + turned[0],
        root.position[1] + turned[1],
        root.position[2] + turned[2],
    ];
    let rotation = numerics_normalize(crate::physical_limits::quaternion_mul(
        root_rotation,
        relative,
    ));
    (position, rotation)
}

unsafe fn cook_cylinder(half_height: f32, radius: f32) -> Result<*mut JPH_Shape, NativeError> {
    let convex = 0.0_f32.max(DEFAULT_CONVEX_RADIUS.min(radius.min(half_height) * 0.1));
    let settings = JPH_CylinderShapeSettings_Create(half_height, radius, convex);
    if settings.is_null() {
        return Err(NativeError::Cook);
    }
    let shape = JPH_CylinderShapeSettings_CreateShape(settings);
    JPH_ShapeSettings_Destroy(settings.cast());
    if shape.is_null() {
        return Err(NativeError::Cook);
    }
    Ok(shape.cast())
}

fn ray_direction(origin: [f32; 3], direction: [f32; 3], max_distance: f32) -> Option<JPH_Vec3> {
    if !origin.iter().all(|v| v.is_finite())
        || !direction.iter().all(|v| v.is_finite())
        || !max_distance.is_finite()
    {
        return None;
    }
    let len =
        (direction[0] * direction[0] + direction[1] * direction[1] + direction[2] * direction[2])
            .sqrt();
    if len < MIN_RAY_DIRECTION || max_distance <= 0.0 {
        return None;
    }
    Some(JPH_Vec3 {
        x: direction[0] / len * max_distance,
        y: direction[1] / len * max_distance,
        z: direction[2] / len * max_distance,
    })
}

/// Debris and parked are excluded for every mask, including one that names
/// every `QueryFilter` bit. A missing bit excludes that layer.
fn query_filter_allows(filter: u32, layer: u32) -> bool {
    match layer {
        LAYER_TERRAIN => filter & QUERY_TERRAIN != 0,
        LAYER_STATIC | LAYER_MOVING_STATIC => filter & QUERY_STATIC != 0,
        LAYER_DYNAMIC => filter & QUERY_DYNAMIC != 0,
        LAYER_AVATAR | LAYER_QUERY => filter & QUERY_AVATAR != 0,
        LAYER_SENSOR | LAYER_PHANTOM => filter & QUERY_SENSOR != 0,
        _ => false,
    }
}

fn install_query_procs() {
    static INSTALL: Once = Once::new();
    INSTALL.call_once(|| {
        // SAFETY:
        // Ownership: `QUERY_PROCS` is a process static. `SetProcs` copies the
        // function pointer into joltc.
        // Lifetime: the static outlives every filter.
        // Threading: `Once` runs this once, before a filter is created.
        // Bounds: the table has one slot.
        unsafe {
            JPH_ObjectLayerFilter_SetProcs(&QUERY_PROCS);
        }
    });
}

static QUERY_PROCS: JPH_ObjectLayerFilter_Procs = JPH_ObjectLayerFilter_Procs {
    ShouldCollide: Some(query_should_collide),
};

unsafe extern "C" fn query_should_collide(user_data: *mut c_void, layer: u32) -> bool {
    if user_data.is_null() {
        return false;
    }
    // SAFETY:
    // Ownership: `user_data` is the caller's stack `u32` of filter bits.
    // Lifetime: `CastRay` calls this before that frame returns, and the
    // filter is destroyed before the bits go out of scope.
    // Threading: the callback runs on the physics thread inside the cast.
    // It does not take `system_lock`.
    // Bounds: one `u32` read. An unknown layer is refused.
    unsafe { query_filter_allows(*user_data.cast::<u32>(), layer) }
}

struct RayBucket {
    origin: [f32; 3],
    direction: [f32; 3],
    limit: usize,
    previous: Option<(u32, [f32; 3])>,
    hits: [JPH_RayCastResult; RAY_COLLECT_CAP],
    count: usize,
}

impl RayBucket {
    fn keep(&mut self, result: JPH_RayCastResult) {
        if self.count == self.limit {
            return;
        }
        let point: [f32; 3] =
            std::array::from_fn(|axis| self.origin[axis] + self.direction[axis] * result.fraction);
        if let Some((body, prev)) = self.previous
            && body == result.bodyID
        {
            let dx = point[0] - prev[0];
            let dy = point[1] - prev[1];
            let dz = point[2] - prev[2];
            if dx * dx + dy * dy + dz * dz < COINCIDENT_EPSILON_SQ {
                return;
            }
        }
        self.hits[self.count] = result;
        self.count += 1;
        self.previous = Some((result.bodyID, point));
    }
}

unsafe extern "C" fn on_ray_all(context: *mut c_void, result: *const JPH_RayCastResult) {
    if context.is_null() || result.is_null() {
        return;
    }
    // SAFETY:
    // Ownership: `context` is the `RayBucket` on the caller's stack.
    // Lifetime: `CastRay3` calls this before that frame returns.
    // Threading: the callback runs on the physics thread inside the cast.
    // It does not take `system_lock` and it does not allocate.
    // Bounds: the write stops at the array length.
    unsafe {
        let bucket = &mut *context.cast::<RayBucket>();
        bucket.keep(*result);
    }
}

unsafe fn cast_closest(
    system: *mut JPH_PhysicsSystem,
    bodies: *mut JPH_BodyInterface,
    origin: [f32; 3],
    ray_dir: JPH_Vec3,
    max_distance: f32,
    filter: u32,
) -> Result<Option<SceneRayHit>, NativeError> {
    let mut bits = filter;
    let object_filter = open_query_filter(&mut bits)?;
    let query = JPH_PhysicsSystem_GetNarrowPhaseQuery(system);
    if query.is_null() {
        JPH_ObjectLayerFilter_Destroy(object_filter);
        return Err(NativeError::System);
    }
    let origin_v = JPH_Vec3 {
        x: origin[0],
        y: origin[1],
        z: origin[2],
    };
    let mut result = JPH_RayCastResult {
        bodyID: INVALID_BODY,
        fraction: 0.0,
        subShapeID2: 0,
    };
    let found = JPH_NarrowPhaseQuery_CastRay(
        query,
        &origin_v,
        &ray_dir,
        &mut result,
        std::ptr::null(),
        object_filter,
        std::ptr::null(),
    );
    let hit = if found {
        Some(fill_hit(
            system,
            bodies,
            origin_v,
            ray_dir,
            max_distance,
            &result,
        ))
    } else {
        None
    };
    JPH_ObjectLayerFilter_Destroy(object_filter);
    Ok(hit)
}

unsafe fn cast_all(
    system: *mut JPH_PhysicsSystem,
    bodies: *mut JPH_BodyInterface,
    origin: [f32; 3],
    ray_dir: JPH_Vec3,
    max_distance: f32,
    filter: u32,
    out: &mut [SceneRayHit],
) -> Result<usize, NativeError> {
    let mut bits = filter;
    let object_filter = open_query_filter(&mut bits)?;
    let query = JPH_PhysicsSystem_GetNarrowPhaseQuery(system);
    if query.is_null() {
        JPH_ObjectLayerFilter_Destroy(object_filter);
        return Err(NativeError::System);
    }
    let origin_v = JPH_Vec3 {
        x: origin[0],
        y: origin[1],
        z: origin[2],
    };
    let settings = JPH_RayCastSettings {
        backFaceModeTriangles: JPH_BackFaceMode_IgnoreBackFaces,
        backFaceModeConvex: JPH_BackFaceMode_IgnoreBackFaces,
        treatConvexAsSolid: true,
    };
    let mut bucket = RayBucket {
        origin,
        direction: [ray_dir.x, ray_dir.y, ray_dir.z],
        limit: out.len().min(RAY_COLLECT_CAP),
        previous: None,
        hits: [JPH_RayCastResult {
            bodyID: INVALID_BODY,
            fraction: 0.0,
            subShapeID2: 0,
        }; RAY_COLLECT_CAP],
        count: 0,
    };
    JPH_NarrowPhaseQuery_CastRay3(
        query,
        &origin_v,
        &ray_dir,
        &settings,
        JPH_CollisionCollectorType_AllHitSorted,
        Some(on_ray_all),
        (&mut bucket as *mut RayBucket).cast(),
        std::ptr::null(),
        object_filter,
        std::ptr::null(),
        std::ptr::null(),
    );
    JPH_ObjectLayerFilter_Destroy(object_filter);
    for (output, result) in out.iter_mut().zip(&bucket.hits[..bucket.count]) {
        *output = fill_hit(system, bodies, origin_v, ray_dir, max_distance, result);
    }
    Ok(bucket.count)
}

/// The layer filter of [`RegionScene::ray_cast_limited`] and when it stops:
/// `RayCastMaxTestedHits` reported hits, or the clock past the remaining
/// ray-cast time. The time starts once the cast holds the native lock, as
/// Pin9 reads `start` inside `lock (_simLock)`
/// (`JoltPhysicsBackend.RayCasts.cs` 249 and 287–290).
#[derive(Clone, Copy, Debug)]
pub(crate) struct CastStop {
    pub filter: u32,
    pub max_tested: u32,
    pub budget: std::time::Duration,
}

/// The layer filter and the collector's stop conditions once the cast holds
/// the native lock.
#[derive(Clone, Copy, Debug)]
struct Limits {
    filter: u32,
    max_tested: u32,
    deadline: std::time::Instant,
}

/// What [`RegionScene::ray_cast_limited`] kept.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct LimitedCast {
    /// Hits written to the caller's span, closest first.
    pub kept: usize,
    /// `RayCastStatus.CutShort`: nothing is kept.
    pub cut_short: bool,
}

/// Jolt's `CastRayCollector` starts at `1 + FLT_EPSILON`. Returning it leaves
/// the early-out where it was (`JoltPhysicsBackend.RayCasts.cs` 59–60).
const INITIAL_EARLY_OUT: f32 = 1.0 + f32::EPSILON;

/// `ClosestHits` (`JoltPhysicsBackend.RayCasts.cs` 62–153).
struct ClosestBucket {
    origin: [f32; 3],
    ray_dir: [f32; 3],
    want: usize,
    max_tested: u32,
    tested: u32,
    deadline: std::time::Instant,
    cut_short: bool,
    early_out: f32,
    kept: [JPH_RayCastResult; RAY_COLLECT_CAP],
    count: usize,
}

impl ClosestBucket {
    fn point(&self, fraction: f32) -> [f32; 3] {
        std::array::from_fn(|axis| self.origin[axis] + self.ray_dir[axis] * fraction)
    }

    fn furthest(&self) -> usize {
        let mut far = 0;
        for i in 1..self.count {
            if self.kept[i].fraction > self.kept[far].fraction {
                far = i;
            }
        }
        far
    }

    /// `ClosestHits.Add`. Returns the new early-out fraction.
    fn add(&mut self, result: JPH_RayCastResult) -> f32 {
        self.tested = self.tested.saturating_add(1);
        if self.tested > self.max_tested || std::time::Instant::now() > self.deadline {
            self.cut_short = true;
            self.early_out = -f32::MAX;
            return self.early_out;
        }
        let point = self.point(result.fraction);
        for i in 0..self.count {
            let held = self.kept[i];
            if held.bodyID != result.bodyID {
                continue;
            }
            let other = self.point(held.fraction);
            let dx = other[0] - point[0];
            let dy = other[1] - point[1];
            let dz = other[2] - point[2];
            if dx * dx + dy * dy + dz * dz < COINCIDENT_EPSILON_SQ {
                if result.fraction < held.fraction {
                    self.kept[i] = result;
                }
                return self.early_out;
            }
        }
        if self.count < self.want {
            self.kept[self.count] = result;
            self.count += 1;
        } else {
            let far = self.furthest();
            if result.fraction.partial_cmp(&self.kept[far].fraction)
                != Some(std::cmp::Ordering::Less)
            {
                return self.early_out;
            }
            self.kept[far] = result;
        }
        if self.count == self.want {
            self.early_out = self.early_out.min(self.kept[self.furthest()].fraction);
        }
        self.early_out
    }
}

unsafe extern "C" fn on_ray_limited(context: *mut c_void, result: *const JPH_RayCastResult) -> f32 {
    if context.is_null() || result.is_null() {
        return -f32::MAX;
    }
    // SAFETY:
    // Ownership: `context` is the `ClosestBucket` on the caller's stack.
    // Lifetime: `CastRay2` calls this before that frame returns.
    // Threading: the callback runs on the physics thread inside the cast.
    // It does not take `system_lock` and it does not allocate.
    // Bounds: `add` writes only below `want`, which is at most the array length.
    unsafe {
        let bucket = &mut *context.cast::<ClosestBucket>();
        bucket.add(*result)
    }
}

unsafe fn cast_limited(
    system: *mut JPH_PhysicsSystem,
    bodies: *mut JPH_BodyInterface,
    origin: [f32; 3],
    ray_dir: JPH_Vec3,
    max_distance: f32,
    stop: Limits,
    out: &mut [SceneRayHit],
) -> Result<LimitedCast, NativeError> {
    let mut bits = stop.filter;
    let object_filter = open_query_filter(&mut bits)?;
    let query = JPH_PhysicsSystem_GetNarrowPhaseQuery(system);
    if query.is_null() {
        JPH_ObjectLayerFilter_Destroy(object_filter);
        return Err(NativeError::System);
    }
    let origin_v = JPH_Vec3 {
        x: origin[0],
        y: origin[1],
        z: origin[2],
    };
    let settings = JPH_RayCastSettings {
        backFaceModeTriangles: JPH_BackFaceMode_IgnoreBackFaces,
        backFaceModeConvex: JPH_BackFaceMode_IgnoreBackFaces,
        treatConvexAsSolid: false,
    };
    let mut bucket = ClosestBucket {
        origin,
        ray_dir: [ray_dir.x, ray_dir.y, ray_dir.z],
        want: out.len().min(RAY_COLLECT_CAP),
        max_tested: stop.max_tested,
        tested: 0,
        deadline: stop.deadline,
        cut_short: false,
        early_out: INITIAL_EARLY_OUT,
        kept: [JPH_RayCastResult {
            bodyID: INVALID_BODY,
            fraction: 0.0,
            subShapeID2: 0,
        }; RAY_COLLECT_CAP],
        count: 0,
    };
    JPH_NarrowPhaseQuery_CastRay2(
        query,
        &origin_v,
        &ray_dir,
        &settings,
        Some(on_ray_limited),
        (&mut bucket as *mut ClosestBucket).cast(),
        std::ptr::null(),
        object_filter,
        std::ptr::null(),
        std::ptr::null(),
    );
    JPH_ObjectLayerFilter_Destroy(object_filter);
    if bucket.cut_short {
        return Ok(LimitedCast {
            kept: 0,
            cut_short: true,
        });
    }
    let kept = &mut bucket.kept[..bucket.count];
    // `SortByFraction`: `Span.Sort` with `float.CompareTo`. That introsort is
    // not stable, so equal fractions take its order, not the collector's.
    crate::net_sort::sort(kept, |a, b| {
        crate::net_sort::float_compare_to(a.fraction, b.fraction)
    });
    for (output, result) in out.iter_mut().zip(kept.iter()) {
        *output = fill_hit(system, bodies, origin_v, ray_dir, max_distance, result);
    }
    Ok(LimitedCast {
        kept: bucket.count,
        cut_short: false,
    })
}

unsafe fn open_query_filter(
    bits: *mut u32,
) -> Result<*mut oxijolt_sys::JPH_ObjectLayerFilter, NativeError> {
    install_query_procs();
    let filter = JPH_ObjectLayerFilter_Create(bits.cast());
    if filter.is_null() {
        Err(NativeError::System)
    } else {
        Ok(filter)
    }
}

unsafe fn fill_hit(
    system: *mut JPH_PhysicsSystem,
    bodies: *mut JPH_BodyInterface,
    origin: JPH_Vec3,
    ray_dir: JPH_Vec3,
    max_distance: f32,
    result: &JPH_RayCastResult,
) -> SceneRayHit {
    let point = JPH_Vec3 {
        x: origin.x + ray_dir.x * result.fraction,
        y: origin.y + ray_dir.y * result.fraction,
        z: origin.z + ray_dir.z * result.fraction,
    };
    let normal = surface_normal(system, result.bodyID, result.subShapeID2, point);
    SceneRayHit {
        body: result.bodyID,
        user_data: JPH_BodyInterface_GetUserData(bodies, result.bodyID),
        child_user_data: 0,
        sub_shape: result.subShapeID2,
        point: [point.x, point.y, point.z],
        normal: [normal.x, normal.y, normal.z],
        distance: max_distance * result.fraction,
    }
}

unsafe fn surface_normal(
    system: *mut JPH_PhysicsSystem,
    body_id: JPH_BodyID,
    sub_shape: u32,
    point: JPH_Vec3,
) -> JPH_Vec3 {
    let mut normal = zero_vec();
    let lock_iface = JPH_PhysicsSystem_GetBodyLockInterface(system);
    if lock_iface.is_null() {
        return normal;
    }
    let mut held = JPH_BodyLockRead {
        lockInterface: std::ptr::null(),
        mutex: std::ptr::null_mut(),
        body: std::ptr::null(),
    };
    JPH_BodyLockInterface_LockRead(lock_iface, body_id, &mut held);
    if !held.body.is_null() {
        JPH_Body_GetWorldSpaceSurfaceNormal(held.body, sub_shape, &point, &mut normal);
    }
    JPH_BodyLockInterface_UnlockRead(lock_iface, &mut held);
    normal
}

fn fmt3(v: [f32; 3]) -> String {
    format!(
        "{:08X},{:08X},{:08X}",
        v[0].to_bits(),
        v[1].to_bits(),
        v[2].to_bits()
    )
}

fn fmt_vec(v: JPH_Vec3) -> String {
    format!(
        "{:08X},{:08X},{:08X}",
        v.x.to_bits(),
        v.y.to_bits(),
        v.z.to_bits()
    )
}

fn fmt_hit(hit: &SceneRayHit) -> String {
    format!(
        "user={:X} point={} normal={} dist={:08X}",
        hit.user_data,
        fmt3(hit.point),
        fmt3(hit.normal),
        hit.distance.to_bits()
    )
}

unsafe fn add_dynamic_box(
    bodies: *mut JPH_BodyInterface,
    shape: *mut JPH_Shape,
    position: JPH_Vec3,
    mass: f32,
    gravity_factor: f32,
) -> Result<JPH_BodyID, NativeError> {
    add_dynamic_posed(
        bodies,
        shape,
        &PosedStatic {
            position,
            rotation: identity_quat(),
            friction: BOX_FRICTION,
            restitution: BOX_RESTITUTION,
            layer: LAYER_DYNAMIC,
            user_data: 0,
            sensor: false,
            kinematic: false,
        },
        mass,
        gravity_factor,
        [[0.0; 3]; 2],
    )
}

/// `CreateBody` for a `Dynamic` descriptor (`JoltPhysicsBackend.cs`
/// 2058–2148): created asleep, with the prim damping, the gravity factor,
/// the speed caps, an explicit mass whose inertia Jolt derives from the
/// shape, and `WhenFast` CCD, which starts the body `Discrete`.
/// `pose.kinematic` is not read. `velocity` is the linear and angular
/// velocity the body starts with (`desc.LinearVelocity` and
/// `desc.AngularVelocity`), set on the creation settings so it does not wake
/// the body.
unsafe fn add_dynamic_posed(
    bodies: *mut JPH_BodyInterface,
    shape: *mut JPH_Shape,
    pose: &PosedStatic,
    mass: f32,
    gravity_factor: f32,
    velocity: [[f32; 3]; 2],
) -> Result<JPH_BodyID, NativeError> {
    if !velocity.iter().flatten().all(|v| v.is_finite()) {
        return Err(NativeError::Bounds);
    }
    let settings = JPH_BodyCreationSettings_Create3(
        shape,
        &pose.position,
        &pose.rotation,
        JPH_MotionType_Dynamic,
        pose.layer,
    );
    if settings.is_null() {
        return Err(NativeError::Body);
    }
    JPH_BodyCreationSettings_SetFriction(settings, pose.friction);
    JPH_BodyCreationSettings_SetRestitution(settings, pose.restitution);
    JPH_BodyCreationSettings_SetIsSensor(settings, pose.sensor);
    JPH_BodyCreationSettings_SetUserData(settings, pose.user_data);
    JPH_BodyCreationSettings_SetLinearDamping(settings, LINEAR_DAMPING);
    JPH_BodyCreationSettings_SetAngularDamping(settings, ANGULAR_DAMPING);
    JPH_BodyCreationSettings_SetGravityFactor(settings, gravity_factor);
    JPH_BodyCreationSettings_SetLinearVelocity(settings, &vec3_of(velocity[0]));
    JPH_BodyCreationSettings_SetAngularVelocity(settings, &vec3_of(velocity[1]));
    JPH_BodyCreationSettings_SetMaxLinearVelocity(settings, MAX_LINEAR_SPEED);
    JPH_BodyCreationSettings_SetMaxAngularVelocity(settings, max_angular_speed());
    JPH_BodyCreationSettings_SetAllowDynamicOrKinematic(settings, true);
    let mass_properties = mass_properties(mass);
    JPH_BodyCreationSettings_SetOverrideMassProperties(
        settings,
        JPH_OverrideMassProperties_CalculateInertia,
    );
    JPH_BodyCreationSettings_SetMassPropertiesOverride(settings, &mass_properties);
    let id = JPH_BodyInterface_CreateAndAddBody(bodies, settings, JPH_Activation_DontActivate);
    JPH_BodyCreationSettings_Destroy(settings);
    if id == INVALID_BODY {
        return Err(NativeError::Body);
    }
    JPH_BodyInterface_SetMotionQuality(bodies, id, JPH_MotionQuality_Discrete);
    Ok(id)
}

/// The process's one contact-procs table.
///
/// The validate slot is empty, as Pin9's `ClearContactValidateProc` leaves
/// it: joltc then accepts every contact without converting the collide
/// result. Added and persisted feed either sink. Removed feeds the log only.
static CONTACT_PROCS: JPH_ContactListener_Procs = JPH_ContactListener_Procs {
    OnContactValidate: None,
    OnContactAdded: Some(on_contact_added),
    OnContactPersisted: Some(on_contact_persisted),
    OnContactRemoved: Some(on_contact_removed),
};

/// Installs [`CONTACT_PROCS`] once and creates a listener whose user data is `sink`.
///
/// This is the crate's only call to `JPH_ContactListener_Create`, so every
/// listener the procs see carries a `ContactSink`. A null return is joltc's
/// allocation failure.
///
/// # Safety
/// `JPH_Init` has succeeded. `sink` is boxed by the caller and stays at that
/// address until the listener is cleared from its system and destroyed. The
/// caller owns the returned listener.
unsafe fn new_contact_listener(sink: &ContactSink) -> *mut JPH_ContactListener {
    static INSTALL: Once = Once::new();
    INSTALL.call_once(|| {
        // SAFETY:
        // Ownership: `CONTACT_PROCS` is a process static. joltc keeps its
        // address in `ManagedContactListener::s_Procs`.
        // Lifetime: the static lives for the process, longer than any listener.
        // Threading: `Once` runs this on one thread, before the first listener
        // exists, so no `Update2` reads the table while it is written. No other
        // code in the crate calls `JPH_ContactListener_SetProcs`.
        // Bounds: four slots. Validate is empty, the other three are set.
        unsafe { JPH_ContactListener_SetProcs(&CONTACT_PROCS) }
    });
    let user = (sink as *const ContactSink).cast_mut().cast::<c_void>();
    JPH_ContactListener_Create(user)
}

/// Reads a listener's sink.
///
/// # Safety
/// `user` is null or the user data of a listener made by
/// [`new_contact_listener`], called during `Update2` on that listener's system.
/// The owning world clears and destroys the listener before it drops the sink,
/// and does not move the box.
unsafe fn sink_at<'a>(user: *mut c_void) -> Option<&'a ContactSink> {
    // SAFETY: as above. The sink is only read through `&`; its mutable state
    // is atomics or a mutex.
    unsafe { user.cast::<ContactSink>().cast_const().as_ref() }
}

/// A contact added during `Update2`.
///
/// # Safety
/// Joltc passes the listener's user data, two bodies, the manifold and the
/// settings to fill, all live for this call.
unsafe extern "C" fn on_contact_added(
    user: *mut c_void,
    body1: *const JPH_Body,
    body2: *const JPH_Body,
    manifold: *const JPH_ContactManifold,
    settings: *mut JPH_ContactSettings,
) {
    // SAFETY: joltc's arguments for this listener, live for this call.
    unsafe { on_contact(user, body1, body2, manifold, settings, PHASE_BEGIN) }
}

/// A contact that was already touching.
///
/// # Safety
/// As for [`on_contact_added`].
unsafe extern "C" fn on_contact_persisted(
    user: *mut c_void,
    body1: *const JPH_Body,
    body2: *const JPH_Body,
    manifold: *const JPH_ContactManifold,
    settings: *mut JPH_ContactSettings,
) {
    // SAFETY: joltc's arguments for this listener, live for this call.
    unsafe { on_contact(user, body1, body2, manifold, settings, PHASE_PERSIST) }
}

/// Added or persisted: the law combines materials, the log records the pair.
///
/// # Safety
/// As for [`on_contact_added`].
unsafe fn on_contact(
    user: *mut c_void,
    body1: *const JPH_Body,
    body2: *const JPH_Body,
    manifold: *const JPH_ContactManifold,
    settings: *mut JPH_ContactSettings,
    phase: u8,
) {
    if body1.is_null() || body2.is_null() {
        return;
    }
    // SAFETY: `user` is this listener's user data (`new_contact_listener`).
    let Some(sink) = (unsafe { sink_at(user) }) else {
        return;
    };
    let done = std::panic::catch_unwind(AssertUnwindSafe(|| match sink {
        ContactSink::Law(law) => {
            if manifold.is_null() || settings.is_null() {
                return;
            }
            // SAFETY: the tag says this listener belongs to a `RegionScene`.
            // The bodies, manifold and settings are joltc's for this call.
            unsafe { combine_materials(law, body1, body2, manifold, settings) };
            // SAFETY: as above. `HandleContactAdded` and `HandleContactPersisted`
            // combine the materials first and then build the report from the
            // combined settings (`JoltPhysicsBackend.cs` 1425–1439, Pin9), so
            // the report reads what `combine_materials` just wrote.
            unsafe { push_scene_report(law, body1, body2, manifold, settings, phase) }
        }
        ContactSink::Log(log) => {
            // SAFETY:
            // Ownership: `GetID` does not take the body.
            // Lifetime: both bodies are live for this callback.
            // Threading: a job worker may be the caller.
            // Bounds: the ids are body ids, not indexes.
            let (a, b) = unsafe { (JPH_Body_GetID(body1), JPH_Body_GetID(body2)) };
            log.push(a, b, phase);
        }
    }));
    if done.is_err() {
        std::process::abort();
    }
}

/// A contact that separated, or a body that was removed. The law ignores it.
///
/// # Safety
/// Joltc passes the listener's user data and its pair, live for this call.
unsafe extern "C" fn on_contact_removed(user: *mut c_void, pair: *const JPH_SubShapeIDPair) {
    if pair.is_null() {
        return;
    }
    // SAFETY: `user` is this listener's user data (`new_contact_listener`).
    let Some(ContactSink::Log(log)) = (unsafe { sink_at(user) }) else {
        return;
    };
    // SAFETY:
    // Ownership: the getters do not take the pair.
    // Lifetime: `pair` is live for this callback.
    // Threading: a job worker may be the caller. The log mutex is the only shared state.
    // Bounds: the ids are body ids, not indexes into the report buffer.
    let (a, b) = unsafe {
        (
            JPH_SubShapeIDPair_GetBody1ID(pair),
            JPH_SubShapeIDPair_GetBody2ID(pair),
        )
    };
    if std::panic::catch_unwind(AssertUnwindSafe(|| log.push(a, b, PHASE_END))).is_err() {
        std::process::abort();
    }
}

/// `CombineMaterials` plus `BounceFromTheSurface` for the two bodies in the drop.
///
/// # Safety
/// The arguments are joltc's for one added or persisted call, all non-null and
/// live, on a listener whose sink is `ContactSink::Law(law)`.
unsafe fn combine_materials(
    law: &ContactLaw,
    body1: *const JPH_Body,
    body2: *const JPH_Body,
    manifold: *const JPH_ContactManifold,
    settings: *mut JPH_ContactSettings,
) {
    // SAFETY:
    // Ownership: the law is the scene's boxed sink; the bodies and the
    // manifold are the ones Jolt passed, and are not taken.
    // Lifetime: the callback runs only inside `Update2` on that scene, which
    // destroys the listener before the box.
    // Threading: the law fields are atomics, and its part table is read
    // under its lock, which the physics thread writes only outside `Update2`.
    // The writes are the two combined material fields Jolt asked the
    // listener to fill.
    // Bounds: a point is read only when the manifold says its count is at
    // least 1, and the index is 0. A part index is checked against its table.
    let (f1, r1) = law.part_material(
        JPH_Body_GetID(body1),
        JPH_ContactManifold_GetSubShapeID1(manifold),
        (JPH_Body_GetFriction(body1), JPH_Body_GetRestitution(body1)),
    );
    let (f2, r2) = law.part_material(
        JPH_Body_GetID(body2),
        JPH_ContactManifold_GetSubShapeID2(manifold),
        (JPH_Body_GetFriction(body2), JPH_Body_GetRestitution(body2)),
    );
    (*settings).combinedFriction = (f1 + f2) * 0.5;
    let combined = (r1 + r2) * 0.5;
    (*settings).combinedRestitution = bounce_restitution(law, body1, body2, manifold, combined);
}

unsafe fn bounce_restitution(
    law: &ContactLaw,
    body1: *const JPH_Body,
    body2: *const JPH_Body,
    manifold: *const JPH_ContactManifold,
    restitution: f32,
) -> f32 {
    let dt = law.step_seconds();
    let points = JPH_ContactManifold_GetPointCount(manifold);
    if restitution <= 0.0 || dt <= 0.0 || points == 0 {
        return restitution;
    }
    let mut normal = zero_vec();
    JPH_ContactManifold_GetWorldSpaceNormal(manifold, &mut normal);
    let dynamic1 = JPH_Body_IsDynamic(body1);
    let dynamic2 = JPH_Body_IsDynamic(body2);
    let gravity_factor = |body, dynamic| {
        if dynamic {
            // SAFETY: The system owns this interface until after listener teardown.
            // Update pins both contact bodies for this callback. Read only the
            // supplied body ID through the no-lock interface while Jolt holds
            // the step locks. No body can be removed or replaced during Update.
            unsafe {
                oxijolt_sys::JPH_BodyInterface_GetGravityFactor(
                    law.bodies_no_lock.load(Ordering::Relaxed),
                    oxijolt_sys::JPH_Body_GetID(body),
                )
            }
        } else {
            0.0
        }
    };
    let g1 = gravity_factor(body1, dynamic1);
    let g2 = gravity_factor(body2, dynamic2);
    let gravity = JPH_Vec3 {
        x: 0.0,
        y: 0.0,
        z: law.gravity_z() * (g2 - g1),
    };
    let pull = -dot(gravity, normal);
    if pull <= 1.0e-3 {
        return restitution;
    }
    let damp1 = linear_damping_of(body1, dynamic1);
    let damp2 = linear_damping_of(body2, dynamic2);
    let damping = damp1.max(damp2);
    let mut p1 = zero_vec();
    let mut p2 = zero_vec();
    JPH_ContactManifold_GetWorldSpaceContactPointOn1(manifold, 0, &mut p1);
    JPH_ContactManifold_GetWorldSpaceContactPointOn2(manifold, 0, &mut p2);
    let mut v1 = zero_vec();
    let mut v2 = zero_vec();
    JPH_Body_GetPointVelocity(body1.cast_mut(), &p1, &mut v1);
    JPH_Body_GetPointVelocity(body2.cast_mut(), &p2, &mut v2);
    let relative = JPH_Vec3 {
        x: v2.x - v1.x,
        y: v2.y - v1.y,
        z: v2.z - v1.z,
    };
    let closing = -dot(relative, normal);
    let height = -JPH_ContactManifold_GetPenetrationDepth(manifold);
    if closing <= MIN_VELOCITY_FOR_RESTITUTION || closing * dt <= height {
        return restitution;
    }
    let before = closing - pull * dt;
    if before <= 0.0 {
        return restitution;
    }
    let fell = before * before / (2.0 * pull) + height + before * dt / 2.0;
    if fell <= 0.0 {
        return restitution;
    }
    let leave = restitution * (2.0 * pull * fell).sqrt();
    let rise = if damping > 1.0e-6 {
        leave / damping - pull / (damping * damping) * (1.0 + damping * leave / pull).ln()
    } else {
        leave * leave / (2.0 * pull)
    };
    if rise <= height {
        return if rise < height / 2.0 { 0.0 } else { 1.0e-4 };
    }
    let mut lo = 0.0_f32;
    let mut hi = (2.0 * pull * (rise - height)).sqrt() + pull * dt + 1.0;
    let slop = law.slop();
    let share = law.share();
    for _ in 0..24 {
        let mid = (lo + hi) / 2.0;
        if apex(height, mid, pull, damping, dt, slop, share) < rise {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let speed = (lo + hi) / 2.0;
    (speed / before).min(2.0)
}

fn apex(
    height: f32,
    mut speed: f32,
    pull: f32,
    damping: f32,
    dt: f32,
    slop: f32,
    share: f32,
) -> f32 {
    let mut y = height;
    let mut i = 0;
    while i < 1024 && speed > 0.0 {
        y += speed * dt;
        if y < -slop {
            y += share * (-slop - y);
        }
        speed = (speed - pull * dt) * (1.0 - damping * dt).max(0.0);
        i += 1;
    }
    y
}

unsafe fn linear_damping_of(body: *const JPH_Body, dynamic: bool) -> f32 {
    if !dynamic {
        return 0.0;
    }
    let motion = JPH_Body_GetMotionProperties(body.cast_mut());
    if motion.is_null() {
        return 0.0;
    }
    JPH_MotionProperties_GetLinearDamping(motion)
}

/// `PushContact`'s report path for the region scene (`JoltPhysicsBackend.cs`
/// 1607–1683, Pin9): the Persist gate, the point on body 1 at manifold index
/// 0, the manifold normal, the relative speed and the impulse estimate, then
/// the ring.
///
/// The sensor-sweep note and the `BodyHadContact` stamps (1614–1626) are
/// backend scene state this row does not port, and the struck-part children
/// (1678–1682) belong to the linkset rows. The gate and the estimator switch
/// read the same wants flags `SetBodyWantsContactEvents` and the create-time
/// descriptor write.
///
/// # Safety
/// The arguments are joltc's for one added or persisted call, all non-null
/// and live, on a listener whose sink is `ContactSink::Law(law)`. `settings`
/// carries the materials `combine_materials` just combined.
unsafe fn push_scene_report(
    law: &ContactLaw,
    body1: *const JPH_Body,
    body2: *const JPH_Body,
    manifold: *const JPH_ContactManifold,
    settings: *const JPH_ContactSettings,
    phase: u8,
) {
    // SAFETY:
    // Ownership: the law is the scene's boxed sink; the bodies, manifold and
    // settings are the ones Jolt passed, and are not taken.
    // Lifetime: the callback runs only inside `Update2` on that scene, which
    // destroys the listener before the box.
    // Threading: the wants table is the `RwLock` the physics thread writes
    // outside `Update2`, and the ring the `Mutex` the workers push and the
    // physics thread drains between updates. A job worker may be the caller.
    // Bounds: a point is read only when the manifold says its count is at
    // least 1, and the index is 0.
    let id1 = JPH_Body_GetID(body1);
    let id2 = JPH_Body_GetID(body2);
    let listening = law.wants(id1) || law.wants(id2);
    // The Persist gate (1633–1635): a continuing pair neither side wants is
    // not forwarded. Begin is never gated.
    if phase == PHASE_PERSIST && !listening {
        return;
    }
    let points = JPH_ContactManifold_GetPointCount(manifold);
    let mut point = zero_vec();
    let mut point2 = zero_vec();
    if points > 0 {
        JPH_ContactManifold_GetWorldSpaceContactPointOn1(manifold, 0, &mut point);
        JPH_ContactManifold_GetWorldSpaceContactPointOn2(manifold, 0, &mut point2);
    }
    let mut normal = zero_vec();
    JPH_ContactManifold_GetWorldSpaceNormal(manifold, &mut normal);
    // How fast they part along the normal where they touch, from the
    // velocities the callback sees: before this step's solve, so an impact
    // reports the speed it struck at (1647–1651).
    let mut relative_speed = 0.0;
    if points > 0 {
        let mut v1 = zero_vec();
        let mut v2 = zero_vec();
        JPH_Body_GetPointVelocity(body1.cast_mut(), &point, &mut v1);
        JPH_Body_GetPointVelocity(body2.cast_mut(), &point2, &mut v2);
        relative_speed = dot(
            JPH_Vec3 {
                x: v2.x - v1.x,
                y: v2.y - v1.y,
                z: v2.z - v1.z,
            },
            normal,
        );
    }
    // The impulse estimate (1653–1673): Jolt's own in-callback estimator,
    // skipped when neither side listens, because nobody reads it.
    let impulse = if listening {
        estimate_impulse(body1, body2, manifold, settings)
    } else {
        0.0
    };
    law.push_report(StoredReport {
        a: id1,
        b: id2,
        phase,
        point: [point.x, point.y, point.z],
        normal: [normal.x, normal.y, normal.z],
        relative_speed,
        impulse,
    });
}

/// `JoltPhysicsSharp.Jolt.EstimateCollisionResponse` plus the sum and the
/// free (`JoltPhysicsBackend.cs` 1660–1673, Pin9): the per-point NORMAL
/// impulses of the two bodies and the manifold, with the combined materials
/// the listener wrote and the solver's velocity iterations, summed from zero
/// in order. The clamp at zero is the `MathF.Max(0f, impulse)` the report
/// constructor applies; a non-finite estimate cannot occur, because the
/// bodies and the manifold come from the solver's finite state.
///
/// # Safety
/// `body1`, `body2`, `manifold` and `settings` are joltc's for one callback,
/// live and non-null. `settings` carries the combined friction and
/// restitution.
unsafe fn estimate_impulse(
    body1: *const JPH_Body,
    body2: *const JPH_Body,
    manifold: *const JPH_ContactManifold,
    settings: *const JPH_ContactSettings,
) -> f32 {
    // SAFETY:
    // Ownership: joltc mallocs `result.contactImpulses` inside the call and
    // this function gives that one allocation back with joltc's own free
    // before returning; nothing else takes ownership.
    // Lifetime: `result` is a stack local that lives past both calls.
    // Threading: the estimator reads only the bodies and the manifold Jolt
    // handed the callback, and allocates with the C runtime's heap; a job
    // worker may be the caller, as the comment at 1653–1658 records for the
    // same call from C#.
    // Bounds: the slice is the `contactImpulseCount` floats joltc malloc'd
    // for this result. A null pointer with a count reads as no impulses.
    let mut result = JPH_CollisionEstimationResult {
        linearVelocity1: zero_vec(),
        angularVelocity1: zero_vec(),
        linearVelocity2: zero_vec(),
        angularVelocity2: zero_vec(),
        frictionPoint: zero_vec(),
        tangent1: zero_vec(),
        tangent2: zero_vec(),
        frictionImpulse1: 0.0,
        frictionImpulse2: 0.0,
        angularFrictionImpulse: 0.0,
        contactImpulseCount: 0,
        contactImpulses: std::ptr::null_mut(),
    };
    JPH_EstimateCollisionResponse(
        body1,
        body2,
        manifold,
        (*settings).combinedFriction,
        (*settings).combinedRestitution,
        MIN_VELOCITY_FOR_RESTITUTION,
        VELOCITY_STEPS.max(1),
        &mut result,
    );
    let mut impulse = 0.0;
    if result.contactImpulseCount > 0 && !result.contactImpulses.is_null() {
        // SAFETY: as above; the slice is the array joltc malloc'd for this
        // result, and the loop only reads it.
        let impulses = unsafe {
            std::slice::from_raw_parts(
                result.contactImpulses as *const f32,
                result.contactImpulseCount as usize,
            )
        };
        for &value in impulses {
            impulse += value;
        }
    }
    // SAFETY: frees the malloc'd array with joltc's own free when the count
    // is not zero, as the binding's `CollisionEstimationResult.Free` does.
    unsafe { JPH_CollisionEstimationResult_FreeMembers(&mut result) };
    impulse.max(0.0)
}

/// The region's physics system for the create-time body step.
///
/// Ported from `JoltPhysicsBackend` `ShouldCollide` and the layer tables in
/// `Initialize`, the contact callbacks, and from `JoltScene.Simulate` /
/// `SimulateSubsteps`, at Tranquillity `41f18f983bb2bfc82e033fed410d361ba57d5aa4`.
/// The C# source is not copied. This type owns the system, the job pool, the
/// scratch allocator and the contact listener. The caller is the physics thread.
pub(crate) struct FlagWorld {
    pub(crate) two_sided_meshes: bool,
    system: *mut JPH_PhysicsSystem,
    bodies: *mut JPH_BodyInterface,
    temp: *mut JPH_TempAllocator,
    jobs: *mut JPH_JobSystem,
    listener: *mut JPH_ContactListener,
    /// Heap address the listener holds. Moving this value does not move it.
    /// Always [`ContactSink::Log`].
    sink: Box<ContactSink>,
}

// SAFETY:
// Ownership: the five pointers belong to this value. The contact sink is a
// `Box` whose heap address the listener holds. Moving the value moves that
// ownership and does not move the log. Nothing else holds the pointers.
// Lifetime: they stay valid until `Drop`, which clears the listener before
// destroying the system.
// Threading: the value is created on the physics thread and used only there
// after the engine has moved onto that thread. Job workers touch the sink
// only during `step`, through the listener, and only its mutex. The value is not shared.
// `Send` lets the still-unopened owner move with the engine. It is not `Sync`.
// Bounds: no index is taken here.
unsafe impl Send for FlagWorld {}

// The collector borrows the owner-thread interface only for one synchronous query.
struct SupportHits {
    bodies: *mut JPH_BodyInterface,
    except: u32,
    avatars: bool,
    limit: usize,
    ids: std::collections::BTreeSet<u32>,
}

unsafe extern "C" fn support_hit(
    context: *mut c_void,
    hit: *const oxijolt_sys::JPH_CollideShapeResult,
) -> f32 {
    // SAFETY: overlap_support exclusively lends the stack collector for this synchronous
    // call on the owner thread. Jolt owns one valid result and its live body ID for
    // this callback. The no-lock interface belongs to the same idle system.
    let (hits, id, layer) = unsafe {
        let hits = &mut *context.cast::<SupportHits>();
        let id = (*hit).bodyID2;
        let layer = oxijolt_sys::JPH_BodyInterface_GetObjectLayer(hits.bodies, id);
        (hits, id, layer)
    };
    if hits.ids.len() < hits.limit
        && id != hits.except
        && (layer == LAYER_DYNAMIC || (hits.avatars && matches!(layer, LAYER_AVATAR | LAYER_QUERY)))
    {
        hits.ids.insert(id);
    }
    if hits.ids.len() == hits.limit {
        -f32::MAX
    } else {
        f32::MAX
    }
}

/// The `OverlapBox` query `WakePrimsAround` runs (`JoltScene.cs`
/// 3439–3465): the distinct dynamic bodies — and, with `avatars`, the avatar
/// markers — overlapping the box at `center` grown by `SupportWakeMargin`
/// (3436), except the body `except`. `WakePrimsAround` doubles the span until
/// one comes back with room to spare; a caller whose table bounds the answer
/// passes the table's size as `limit`, and the collector stops there.
fn overlap_dynamic_bodies(
    system: *mut JPH_PhysicsSystem,
    center: [f32; 3],
    half: [f32; 3],
    rotation: [f32; 4],
    except: u32,
    avatars: bool,
    limit: usize,
) -> std::collections::BTreeSet<u32> {
    use oxijolt_sys::{
        JPH_CollideShapeSettings_Init, JPH_NarrowPhaseQuery_CollideShape,
        JPH_PhysicsSystem_GetBodyInterfaceNoLock, JPH_PhysicsSystem_GetNarrowPhaseQuery,
        JPH_RMat4_RotationTranslation,
    };
    let reach = half.map(|n| n + 0.05);
    let Some(rotation) = native_rotation(rotation) else {
        return std::collections::BTreeSet::new();
    };
    if limit == 0
        || !center.iter().all(|n| n.is_finite())
        || !reach.iter().all(|&n| n.is_finite() && n > 0.0)
    {
        return std::collections::BTreeSet::new();
    }
    let mut transform = std::mem::MaybeUninit::uninit();
    let mut settings = std::mem::MaybeUninit::uninit();
    // SAFETY: this caller holds the system and owns the temporary shape
    // reference, released after the synchronous query. Jolt initializes both
    // local outputs. The owner thread runs between updates, and the query and
    // collector cannot outlive this call. Extents are positive, the quaternion
    // is unit, and the collector stores at most the caller's bounded body
    // count or 16 probe hits.
    unsafe {
        let shape = JPH_BoxShape_Create(&native_vec(reach), convex_radius(reach));
        if shape.is_null() {
            return std::collections::BTreeSet::new();
        }
        let mut hits = SupportHits {
            bodies: JPH_PhysicsSystem_GetBodyInterfaceNoLock(system),
            except,
            avatars,
            limit,
            ids: std::collections::BTreeSet::new(),
        };
        JPH_RMat4_RotationTranslation(transform.as_mut_ptr(), &rotation, &native_vec(center));
        JPH_CollideShapeSettings_Init(settings.as_mut_ptr());
        JPH_NarrowPhaseQuery_CollideShape(
            JPH_PhysicsSystem_GetNarrowPhaseQuery(system),
            shape.cast(),
            &native_vec([1.0; 3]),
            transform.as_ptr(),
            settings.as_ptr(),
            &mut native_vec([0.0; 3]),
            Some(support_hit),
            (&raw mut hits).cast(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
        );
        JPH_Shape_Destroy(shape.cast());
        hits.ids
    }
}

fn native_vec([x, y, z]: [f32; 3]) -> JPH_Vec3 {
    JPH_Vec3 { x, y, z }
}

/// D156 keeps the actor's supplied bits and gives Jolt a unit rotation.
/// Scale first on overflow so even a large finite quaternion has a direction.
pub(crate) fn unit_body_rotation(q: [f32; 4]) -> Option<[f32; 4]> {
    if !q.iter().all(|v| v.is_finite()) {
        return None;
    }
    let norm = q.iter().map(|v| v * v).sum::<f32>();
    if norm < 1.0e-8 {
        return None;
    }
    if (norm - 1.0).abs() <= 1.0e-6 {
        return Some(q);
    }
    if norm.is_finite() {
        let length = norm.sqrt();
        return Some(q.map(|v| v / length));
    }
    let max = q.into_iter().map(f32::abs).fold(0.0, f32::max);
    let scaled = q.map(|v| v / max);
    let length = scaled.iter().map(|v| v * v).sum::<f32>().sqrt();
    Some(scaled.map(|v| v / length))
}

fn native_rotation(q: [f32; 4]) -> Option<JPH_Quat> {
    unit_body_rotation(q).map(|[x, y, z, w]| JPH_Quat { x, y, z, w })
}

impl FlagWorld {
    /// Query the grown, oriented support box on the current body table.
    pub(crate) fn overlap_support(
        &self,
        center: [f32; 3],
        half: [f32; 3],
        rotation: [f32; 4],
        except: u32,
        avatars: bool,
        limit: usize,
    ) -> std::collections::BTreeSet<u32> {
        overlap_dynamic_bodies(self.system, center, half, rotation, except, avatars, limit)
    }

    pub(crate) fn move_kinematic(
        &mut self,
        id: u32,
        position: [f32; 3],
        rotation: [f32; 4],
        seconds: f32,
    ) -> bool {
        let Some(mut rotation) = native_rotation(rotation) else {
            return false;
        };
        if id == INVALID_BODY
            || !position.iter().all(|n| n.is_finite())
            || !seconds.is_finite()
            || seconds <= 0.0
        {
            return false;
        }
        // SAFETY: the owner thread exclusively borrows the live body's interface
        // between updates. Jolt copies the two stack values during this call.
        // The id is issued by this system, motion is checked, position is finite,
        // rotation is unit and the step duration is finite and positive.
        unsafe {
            if oxijolt_sys::JPH_BodyInterface_GetMotionType(self.bodies, id)
                != JPH_MotionType_Kinematic
            {
                return false;
            }
            oxijolt_sys::JPH_BodyInterface_MoveKinematic(
                self.bodies,
                id,
                &mut native_vec(position),
                &mut rotation,
                seconds,
            );
        }
        true
    }

    pub(crate) fn set_transform(
        &mut self,
        id: u32,
        position: [f32; 3],
        rotation: [f32; 4],
        wake: bool,
    ) -> bool {
        let Some(rotation) = native_rotation(rotation) else {
            return false;
        };
        if id == INVALID_BODY || !position.iter().all(|n| n.is_finite()) {
            return false;
        }
        // SAFETY: this owner-thread interface and its issued body id stay live
        // between steps. Jolt copies the finite vector and unit quaternion from
        // these stack values and takes no ownership of them.
        unsafe {
            oxijolt_sys::JPH_BodyInterface_SetPositionAndRotation(
                self.bodies,
                id,
                &native_vec(position),
                &rotation,
                if wake {
                    oxijolt_sys::JPH_Activation_Activate
                } else {
                    JPH_Activation_DontActivate
                },
            );
        }
        true
    }

    /// Creates a system that can hold `max_bodies` bodies. Gravity is along Z.
    pub(crate) fn open(
        max_bodies: u32,
        gravity_z: f32,
        config: &crate::JoltConfig,
    ) -> Result<Self, NativeError> {
        if !crate::thread::on_physics_thread() {
            return Err(NativeError::OffThread);
        }
        if max_bodies == 0 {
            return Err(NativeError::System);
        }
        ensure_foundation()?;
        let _guard = system_lock();
        // SAFETY:
        // Ownership: this block owns every pointer it creates. A null return
        // destroys the ones still owned. The system takes the three layer
        // tables. The body interface is not owned separately.
        // Lifetime: `settings`, `gravity` and the job config are locals. The
        // create calls copy them before returning.
        // Threading: `system_lock` is held and `JPH_Init` has succeeded. The
        // caller is the physics thread.
        // Bounds: ten object layers and three broad-phase layers. Every map
        // and enable uses a layer in `0..10` and a broad-phase layer in `0..3`.
        // `max_bodies` is non-zero. Pair and contact caps are clamped. The job
        // pool asks for two threads, not a forced single thread. The listener
        // comes from `new_contact_listener` and its user data is the heap
        // address of a `ContactSink::Log`, which holds at most `CONTACT_CAP`
        // reports.
        unsafe { open_world(max_bodies, gravity_z, config) }
    }

    /// Adds one box, asleep. `INVALID_BODY` means the table did not take it.
    pub(crate) fn add_box(&mut self, body: &BoxBody) -> u32 {
        // SAFETY:
        // Ownership: the shape and the creation settings are destroyed before
        // this returns. The body id, when valid, is owned by the system until
        // `remove` or `Drop`.
        // Lifetime: the vectors and the quaternion are locals. Create copies
        // them. `bodies` and `system` live until `Drop`.
        // Threading: the caller is the physics thread, the same thread that
        // opened this world.
        // Bounds: `layer` is a `PhysicsLayer` value the caller already chose,
        // in `0..10`. The convex radius is finite and at least 0.
        unsafe { add_box(self.bodies, body) }
    }

    /// Removes one body and frees its slot. An invalid id does nothing.
    pub(crate) fn remove(&mut self, id: u32) {
        if id == INVALID_BODY {
            return;
        }
        // SAFETY:
        // Ownership: `id` came from `add_box` on this world and has not been
        // removed. This is the one destroy of that body.
        // Lifetime: `bodies` lives until `Drop`, which is after this call.
        // Threading: the caller is the physics thread.
        // Bounds: the id is one this system issued, not an index into a buffer.
        unsafe {
            JPH_BodyInterface_RemoveAndDestroyBody(self.bodies, id);
        }
        if let Some(log) = self.sink.log() {
            log.forget(id);
        }
    }

    /// Records whether this body wants contact events. A continuing contact
    /// is kept only when one side does.
    pub(crate) fn watch_contact(&mut self, id: u32, wants: bool) {
        if id == INVALID_BODY {
            return;
        }
        if let Some(log) = self.sink.log() {
            log.watch(id, wants);
        }
    }

    /// Wakes one dynamic body. An invalid id does nothing.
    pub(crate) fn activate(&mut self, id: u32) {
        if id == INVALID_BODY {
            return;
        }
        // SAFETY:
        // Ownership: `id` is a live body of this system. Activate does not
        // take ownership.
        // Lifetime: `bodies` lives until `Drop`.
        // Threading: the caller is the physics thread.
        // Bounds: the id is one this system issued.
        unsafe {
            JPH_BodyInterface_ActivateBody(self.bodies, id);
        }
    }

    /// One backend step of `dt` seconds, split into `collision_steps` solver slices.
    pub(crate) fn step(&mut self, dt: f32, collision_steps: i32) -> bool {
        if !dt.is_finite() || dt <= 0.0 {
            return false;
        }
        let slices = if collision_steps > 0 {
            collision_steps
        } else {
            1
        };
        // Reports left from a removal are discarded before this update.
        let _ = self.drain_contacts();
        // SAFETY:
        // Ownership: the system, scratch allocator and job pool belong to this
        // value. The step does not take them.
        // Lifetime: all three live until `Drop`. The contact sink outlives this
        // call. Workers push into it only while `Update2` runs.
        // Threading: the caller is the physics thread. The job pool's workers
        // run only inside this call, and this thread does not hold the log lock.
        // Bounds: `slices` is at least 1. `dt` is finite and positive. The log
        // keeps at most `CONTACT_CAP` reports.
        unsafe {
            JPH_PhysicsSystem_Update2(self.system, dt, slices, self.temp, self.jobs)
                == JPH_PhysicsUpdateError_None
        }
    }

    /// Contact reports from the update that just returned, in arrival order.
    /// A report past [`CONTACT_CAP`] was already dropped.
    pub(crate) fn drain_contacts(&mut self) -> Vec<ReportedContact> {
        self.sink.log().map(ContactLog::drain).unwrap_or_default()
    }

    /// One backend update of `collision_steps` slices.
    ///
    /// `on_slice` runs before each slice, on this thread or a Jolt worker.
    /// It must be [`Send`]: the worker is a different thread. Body access is
    /// the [`StepAccess`] argument, which cannot leave the call.
    pub(crate) fn step_with_listener<F>(
        &mut self,
        dt: f32,
        collision_steps: i32,
        mut on_slice: F,
    ) -> bool
    where
        F: FnMut(f32, StepAccess<'_>) + Send,
    {
        if !dt.is_finite() || dt <= 0.0 {
            return false;
        }
        let slices = if collision_steps > 0 {
            collision_steps
        } else {
            1
        };
        // Reports left from a removal are not this update's contacts.
        let _ = self.drain_contacts();
        install_step_procs();
        let bodies = {
            // SAFETY:
            // Ownership: the interface belongs to the system. The hook does not
            // destroy it.
            // Lifetime: the system lives until `Drop`. The pointer is copied into
            // the hook, which stays on this stack until `Update2` returns.
            // Threading: the pointer is read from the physics thread. The listener
            // uses it only through `StepAccess` during the callback.
            // Bounds: one system pointer.
            unsafe { JPH_PhysicsSystem_GetBodyInterfaceNoLock(self.system) }
        };
        let mut hook = SliceHook {
            callback: &mut on_slice,
            bodies,
        };
        // SAFETY:
        // Ownership: the listener is created here and `ListenerGuard` destroys
        // it, including when `on_slice` unwinds. The procs live for the process.
        // Lifetime: `hook` and `on_slice` stay on this stack until `Update2`
        // returns. The listener stores only the hook pointer.
        // Threading: `Update2` may call the listener on a job-pool worker.
        // `on_slice` is `Send`. The callback must not take the locking body
        // interface. `StepAccess` is not `Send` and its lifetime is the call.
        // Bounds: `slices` is at least 1. `dt` is finite and positive.
        unsafe {
            let listener = JPH_PhysicsStepListener_Create(
                &mut hook as *mut SliceHook<'_> as *mut std::os::raw::c_void,
            );
            if listener.is_null() {
                return false;
            }
            let _guard = ListenerGuard {
                system: self.system,
                listener,
            };
            JPH_PhysicsSystem_AddStepListener(self.system, listener);
            JPH_PhysicsSystem_Update2(self.system, dt, slices, self.temp, self.jobs)
                == JPH_PhysicsUpdateError_None
        }
    }

    /// Position, linear and angular velocity, and the active flag. An invalid id is still.
    pub(crate) fn pose(&self, id: u32) -> BodyPose {
        if id == INVALID_BODY {
            return BodyPose {
                position: [0.0; 3],
                velocity: [0.0; 3],
                angular: [0.0; 3],
                rotation: [0.0, 0.0, 0.0, 1.0],
                active: false,
            };
        }
        // SAFETY:
        // Ownership: the reads do not take the body.
        // Lifetime: `bodies` lives until `Drop`. The out vectors are locals.
        // Threading: the caller is the physics thread.
        // Bounds: the id is one this system issued.
        unsafe {
            let mut position = JPH_Vec3 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            };
            let mut velocity = JPH_Vec3 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            };
            let mut angular = JPH_Vec3 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            };
            let mut rotation = JPH_Quat {
                x: 0.0,
                y: 0.0,
                z: 0.0,
                w: 1.0,
            };
            JPH_BodyInterface_GetPosition(self.bodies, id, &mut position);
            JPH_BodyInterface_GetLinearVelocity(self.bodies, id, &mut velocity);
            JPH_BodyInterface_GetAngularVelocity(self.bodies, id, &mut angular);
            JPH_BodyInterface_GetRotation(self.bodies, id, &mut rotation);
            let active = JPH_BodyInterface_IsActive(self.bodies, id);
            BodyPose {
                position: [position.x, position.y, position.z],
                velocity: [velocity.x, velocity.y, velocity.z],
                angular: [angular.x, angular.y, angular.z],
                rotation: [rotation.x, rotation.y, rotation.z, rotation.w],
                active,
            }
        }
    }

    /// The gravity factor last written on this body. An invalid id is 1.
    pub(crate) fn gravity_factor(&self, id: u32) -> f32 {
        if id == INVALID_BODY {
            return 1.0;
        }
        // SAFETY:
        // Ownership: the read does not take the body.
        // Lifetime: `bodies` lives until `Drop`.
        // Threading: the caller is the physics thread.
        // Bounds: the id is one this system issued.
        unsafe { JPH_BodyInterface_GetGravityFactor(self.bodies, id) }
    }

    /// Replaces linear velocity. A non-finite component is refused.
    pub(crate) fn set_linear_velocity(&mut self, id: u32, velocity: [f32; 3]) -> bool {
        if id == INVALID_BODY || !velocity.iter().all(|component| component.is_finite()) {
            return false;
        }
        let velocity = JPH_Vec3 {
            x: velocity[0],
            y: velocity[1],
            z: velocity[2],
        };
        // SAFETY:
        // Ownership: the write does not take the body. The vector is a local
        // and the call copies it.
        // Lifetime: `bodies` lives until `Drop`.
        // Threading: the caller is the physics thread, outside `step`.
        // Bounds: the id is one this system issued. Each component is finite.
        unsafe {
            JPH_BodyInterface_SetLinearVelocity(self.bodies, id, &velocity);
        }
        true
    }

    /// Replaces angular velocity. A non-finite component is refused.
    pub(crate) fn set_angular_velocity(&mut self, id: u32, angular: [f32; 3]) -> bool {
        if id == INVALID_BODY || !angular.iter().all(|component| component.is_finite()) {
            return false;
        }
        let mut angular = JPH_Vec3 {
            x: angular[0],
            y: angular[1],
            z: angular[2],
        };
        // SAFETY:
        // Ownership: the write does not take the body. The vector is a local
        // and the call copies it.
        // Lifetime: `bodies` lives until `Drop`.
        // Threading: the caller is the physics thread, outside `step`.
        // Bounds: the id is one this system issued. Each component is finite.
        unsafe {
            JPH_BodyInterface_SetAngularVelocity(self.bodies, id, &mut angular);
        }
        true
    }

    /// Replaces orientation. A non-finite component is refused. The id stays.
    ///
    /// Does not wake the body. Pin9's recreate copies the orientation into the
    /// new body (`JoltPrim.cs` 572) rather than leaving identity.
    pub(crate) fn set_rotation(&mut self, id: u32, rotation: [f32; 4]) -> bool {
        if id == INVALID_BODY {
            return false;
        }
        let Some(mut rotation) = native_rotation(rotation) else {
            return false;
        };
        // SAFETY:
        // Ownership: the write does not take the body. The quaternion is a
        // local and the call copies it.
        // Lifetime: `bodies` lives until `Drop`.
        // Threading: the caller is the physics thread, outside `step`.
        // Bounds: the id is one this system issued. The quaternion is unit length.
        unsafe {
            JPH_BodyInterface_SetRotation(
                self.bodies,
                id,
                &mut rotation,
                JPH_Activation_DontActivate,
            );
        }
        true
    }

    /// Replaces the gravity factor. A non-finite value is refused.
    pub(crate) fn set_gravity_factor(&mut self, id: u32, factor: f32) -> bool {
        if id == INVALID_BODY || !factor.is_finite() {
            return false;
        }
        // SAFETY:
        // Ownership: the write does not take the body.
        // Lifetime: `bodies` lives until `Drop`.
        // Threading: the caller is the physics thread, outside `step`.
        // Bounds: the id is one this system issued. `factor` is finite.
        unsafe {
            JPH_BodyInterface_SetGravityFactor(self.bodies, id, factor);
        }
        true
    }

    /// Moves one body onto `layer`. The id stays. A layer outside `0..10` is refused.
    pub(crate) fn set_object_layer(&mut self, id: u32, layer: u32) -> bool {
        if id == INVALID_BODY || layer >= REGION_LAYERS {
            return false;
        }
        // SAFETY:
        // Ownership: the write does not take the body.
        // Lifetime: `bodies` lives until `Drop`.
        // Threading: the caller is the physics thread, outside `step`.
        // Bounds: `layer` is below `REGION_LAYERS` (10). The id is one this system issued.
        unsafe {
            JPH_BodyInterface_SetObjectLayer(self.bodies, id, layer);
        }
        true
    }

    /// Sets the sensor flag in place. The id stays.
    pub(crate) fn set_sensor(&mut self, id: u32, sensor: bool) -> bool {
        if id == INVALID_BODY {
            return false;
        }
        // SAFETY:
        // Ownership: the write does not take the body.
        // Lifetime: `bodies` lives until `Drop`.
        // Threading: the caller is the physics thread, outside `step`.
        // Bounds: the id is one this system issued.
        unsafe {
            JPH_BodyInterface_SetIsSensor(self.bodies, id, sensor);
        }
        true
    }

    /// The sensor bit on this body. An invalid id is not a sensor.
    ///
    /// This is the backend flag `SetBodySensor` writes (`JoltPrim.cs`
    /// 2264), not the layer or the cached volume-detect flag.
    pub(crate) fn is_sensor(&self, id: u32) -> bool {
        if id == INVALID_BODY {
            return false;
        }
        // SAFETY:
        // Ownership: the read does not take the body.
        // Lifetime: `bodies` lives until `Drop`.
        // Threading: the caller is the physics thread, outside `step`.
        // Bounds: the id is one this system issued.
        unsafe { JPH_BodyInterface_IsSensor(self.bodies, id) }
    }

    /// Swaps the box shape and keeps the body id. `half` is metres on each axis.
    ///
    /// `SetBodyShape` passes `recomputeMass: false` (`JoltPhysicsBackend.cs` 2264).
    /// The caller writes the mass afterwards.
    pub(crate) fn replace_box(&mut self, id: u32, half: [f32; 3]) -> bool {
        if id == INVALID_BODY || !half.iter().all(|axis| axis.is_finite() && *axis > 0.0) {
            return false;
        }
        // SAFETY:
        // Ownership: this call creates the shape and destroys that reference
        // before returning. `SetShape` retains the body's own reference.
        // Lifetime: the half-extent vector is a local. `bodies` lives until `Drop`.
        // Threading: the caller is the physics thread, outside `step`.
        // Bounds: the id is one this system issued. Each half is finite and positive.
        unsafe {
            let half_vec = JPH_Vec3 {
                x: half[0],
                y: half[1],
                z: half[2],
            };
            let shape = JPH_BoxShape_Create(&half_vec, convex_radius(half));
            if shape.is_null() {
                return false;
            }
            JPH_BodyInterface_SetShape(
                self.bodies,
                id,
                shape as *const JPH_Shape,
                false,
                JPH_Activation_DontActivate,
            );
            JPH_Shape_Destroy(shape as *mut JPH_Shape);
        }
        true
    }

    /// Swaps in a sphere of `radius` metres and keeps the body id.
    ///
    /// Pin9's sphere is `max(0.001, size/2)` (`JoltPhysicsBackend.CreateSphereShape`).
    pub(crate) fn replace_sphere(&mut self, id: u32, radius: f32) -> bool {
        if id == INVALID_BODY || !radius.is_finite() || radius <= 0.0 {
            return false;
        }
        let radius = radius.max(0.001);
        // SAFETY:
        // Ownership: this call creates the sphere and destroys that reference
        // before returning. `SetShape` retains the body's own reference.
        // Lifetime: `bodies` lives until `Drop`.
        // Threading: the caller is the physics thread, outside `step`.
        // Bounds: the id is one this system issued. `radius` is finite and at least 0.001.
        unsafe {
            let shape = JPH_SphereShape_Create(radius);
            if shape.is_null() {
                return false;
            }
            JPH_BodyInterface_SetShape(
                self.bodies,
                id,
                shape as *const JPH_Shape,
                false,
                JPH_Activation_DontActivate,
            );
            JPH_Shape_Destroy(shape as *mut JPH_Shape);
        }
        true
    }

    /// Mass from the shape volume times `density`, the `SetBodyDensity` record.
    ///
    /// A dynamic body receives the shape inertia scaled to that mass. A kinematic body keeps
    /// the recorded mass and does not rewrite motion properties, matching
    /// `SetBodyDensity` when the motion type is not dynamic.
    pub(crate) fn apply_density(
        &mut self,
        id: u32,
        density: f32,
        mass_volume: Option<f64>,
    ) -> Option<f32> {
        if id == INVALID_BODY || !density.is_finite() || density <= 0.0 {
            return None;
        }
        // SAFETY:
        // Ownership: the lock is taken and released here. The shape pointer is
        // the body's and is not destroyed. Jolt fills a local mass tensor and
        // copies it into the motion properties the body already owns.
        // Lifetime: the lock is a local. `system` and `bodies` live until `Drop`.
        // Threading: the caller is the physics thread, outside `step`.
        // Bounds: the id is one this system issued. `density` is finite and positive.
        unsafe {
            let shape = JPH_BodyInterface_GetShape(self.bodies, id);
            if shape.is_null() {
                return None;
            }
            // `OwnVolume` (`JoltPrim.cs` 1320): the `double` cast where it is
            // used, else the shape's own `float` volume.
            let volume = match mass_volume {
                Some(volume) if volume > 0.0 => volume as f32,
                _ => JPH_Shape_GetVolume(shape),
            };
            if !volume.is_finite() || volume < 0.0 {
                return None;
            }
            let mass = (volume * density).max(1.0e-3);
            if !mass.is_finite() {
                return None;
            }
            // The body-interface read takes its own lock. Only the owner can
            // change motion type between this read and the mass-properties write.
            if JPH_BodyInterface_GetMotionType(self.bodies, id) != JPH_MotionType_Dynamic {
                return Some(mass);
            }
            write_body_mass(self.system, id, shape, mass).then_some(mass)
        }
    }

    /// `HoldSelected` or `ReleaseSelected`: kinematic and asleep, or dynamic.
    ///
    /// Velocity is cleared. The caller reapplies mass after a release.
    pub(crate) fn set_kept_still(&mut self, id: u32, still: bool) -> bool {
        if id == INVALID_BODY {
            return false;
        }
        let motion = if still {
            JPH_MotionType_Kinematic
        } else {
            JPH_MotionType_Dynamic
        };
        let zero = JPH_Vec3 {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        };
        // SAFETY:
        // Ownership: the writes do not take the body.
        // Lifetime: the zero vector is a local. `bodies` lives until `Drop`.
        // Threading: the caller is the physics thread, outside `step`.
        // Bounds: the id is one this system issued. The body was created movable.
        unsafe {
            JPH_BodyInterface_SetMotionType(self.bodies, id, motion, JPH_Activation_DontActivate);
            JPH_BodyInterface_SetLinearVelocity(self.bodies, id, &zero);
            if still {
                JPH_BodyInterface_DeactivateBody(self.bodies, id);
            } else {
                JPH_BodyInterface_ActivateBody(self.bodies, id);
            }
        }
        true
    }
}

/// No-lock body access for one step-listener call.
///
/// Not [`Send`] and not [`Copy`]. The lifetime is the callback, so a worker
/// cannot keep the pointer after it returns.
pub(crate) struct StepAccess<'a> {
    bodies: *mut JPH_BodyInterface,
    _scope: PhantomData<&'a Cell<()>>,
}

impl StepAccess<'_> {
    /// Position, linear and angular velocity, and whether the body is active.
    pub(crate) fn pose(&self, id: u32) -> BodyPose {
        if id == INVALID_BODY || self.bodies.is_null() {
            return BodyPose {
                position: [0.0; 3],
                velocity: [0.0; 3],
                angular: [0.0; 3],
                rotation: [0.0, 0.0, 0.0, 1.0],
                active: false,
            };
        }
        // SAFETY:
        // Ownership: the reads do not take the body.
        // Lifetime: the interface belongs to the system that issued `id`.
        // This value's lifetime is the listener call.
        // Threading: this is the no-lock interface, used from a step listener.
        // Bounds: the id is one that system issued.
        unsafe {
            let mut position = JPH_Vec3 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            };
            let mut velocity = JPH_Vec3 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            };
            let mut angular = JPH_Vec3 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            };
            let mut rotation = JPH_Quat {
                x: 0.0,
                y: 0.0,
                z: 0.0,
                w: 1.0,
            };
            JPH_BodyInterface_GetPosition(self.bodies, id, &mut position);
            JPH_BodyInterface_GetLinearVelocity(self.bodies, id, &mut velocity);
            JPH_BodyInterface_GetAngularVelocity(self.bodies, id, &mut angular);
            JPH_BodyInterface_GetRotation(self.bodies, id, &mut rotation);
            let active = JPH_BodyInterface_IsActive(self.bodies, id);
            BodyPose {
                position: [position.x, position.y, position.z],
                velocity: [velocity.x, velocity.y, velocity.z],
                angular: [angular.x, angular.y, angular.z],
                rotation: [rotation.x, rotation.y, rotation.z, rotation.w],
                active,
            }
        }
    }

    /// Replaces linear velocity. A non-finite component is refused.
    pub(crate) fn set_linear_velocity(&self, id: u32, velocity: [f32; 3]) -> bool {
        if id == INVALID_BODY
            || self.bodies.is_null()
            || !velocity.iter().all(|part| part.is_finite())
        {
            return false;
        }
        let velocity = JPH_Vec3 {
            x: velocity[0],
            y: velocity[1],
            z: velocity[2],
        };
        // SAFETY: as [`Self::pose`]. The call copies the local vector.
        unsafe {
            JPH_BodyInterface_SetLinearVelocity(self.bodies, id, &velocity);
        }
        true
    }

    /// Replaces angular velocity. A non-finite component is refused.
    pub(crate) fn set_angular_velocity(&self, id: u32, angular: [f32; 3]) -> bool {
        if id == INVALID_BODY
            || self.bodies.is_null()
            || !angular.iter().all(|part| part.is_finite())
        {
            return false;
        }
        let mut angular = JPH_Vec3 {
            x: angular[0],
            y: angular[1],
            z: angular[2],
        };
        // SAFETY: as [`Self::pose`]. The call copies the local vector.
        unsafe {
            JPH_BodyInterface_SetAngularVelocity(self.bodies, id, &mut angular);
        }
        true
    }

    /// Replaces the gravity factor. A non-finite value is refused.
    pub(crate) fn set_gravity_factor(&self, id: u32, factor: f32) -> bool {
        if id == INVALID_BODY || self.bodies.is_null() || !factor.is_finite() {
            return false;
        }
        // SAFETY: as [`Self::pose`].
        unsafe {
            JPH_BodyInterface_SetGravityFactor(self.bodies, id, factor);
        }
        true
    }
}

trait StepCallback: Send {
    fn on_slice(&mut self, dt: f32, access: StepAccess<'_>);
}

impl<F> StepCallback for F
where
    F: FnMut(f32, StepAccess<'_>) + Send,
{
    fn on_slice(&mut self, dt: f32, access: StepAccess<'_>) {
        self(dt, access);
    }
}

struct SliceHook<'a> {
    callback: &'a mut dyn StepCallback,
    bodies: *mut JPH_BodyInterface,
}

struct ListenerGuard {
    system: *mut JPH_PhysicsSystem,
    listener: *mut JPH_PhysicsStepListener,
}

impl Drop for ListenerGuard {
    fn drop(&mut self) {
        // SAFETY:
        // Ownership: this guard is the one remove and the one destroy.
        // Lifetime: both pointers were issued for this update.
        // Threading: `Update2` has returned or is unwinding on this thread.
        // Bounds: one listener.
        unsafe {
            JPH_PhysicsSystem_RemoveStepListener(self.system, self.listener);
            JPH_PhysicsStepListener_Destroy(self.listener);
        }
    }
}

static STEP_PROCS: JPH_PhysicsStepListener_Procs = JPH_PhysicsStepListener_Procs {
    OnStep: Some(drive_step_listener),
};

fn install_step_procs() {
    static INSTALL: Once = Once::new();
    INSTALL.call_once(|| {
        // SAFETY:
        // Ownership: `STEP_PROCS` is a process-lifetime static. SetProcs stores
        // the pointer and does not free it.
        // Lifetime: the static outlives every listener.
        // Threading: `Once` runs this on the first caller. Later calls do not.
        // Bounds: one proc table.
        unsafe { JPH_PhysicsStepListener_SetProcs(&STEP_PROCS) }
    });
}

/// Jolt calls this before each collision slice.
///
/// # Safety
///
/// `user` is the `SliceHook` pointer passed to `JPH_PhysicsStepListener_Create`
/// for the update that is running, or null. `context` is Jolt's step context
/// for this call, or null. Both are valid only until this function returns.
/// The hook stays on `step_with_listener`'s stack until `Update2` returns.
/// The callback is [`Send`]. [`StepAccess`] lasts for this call only.
unsafe extern "C" fn drive_step_listener(
    user: *mut std::os::raw::c_void,
    context: *const JPH_PhysicsStepListenerContext,
) {
    if user.is_null() || context.is_null() {
        return;
    }
    let dt = {
        // SAFETY:
        // Ownership: `context` is Jolt's step context. This reads one field.
        // Lifetime: the pointer is valid for this call.
        // Threading: Jolt calls this before a collision slice, on this thread
        // or a worker.
        // Bounds: the null check is above. `deltaTime` is one `f32`.
        unsafe { (*context).deltaTime }
    };
    if !dt.is_finite() || dt <= 0.0 {
        return;
    }
    let hook = {
        // SAFETY:
        // Ownership: `user` is the `SliceHook` created in `step_with_listener`.
        // Lifetime: that hook stays on the update's stack until `Update2`
        // returns. The `'static` cast lasts only for this call.
        // Threading: the same update that installed the listener. The callback
        // is `Send`.
        // Bounds: one hook pointer, checked non-null above.
        unsafe { &mut *(user as *mut SliceHook<'static>) }
    };
    let access = StepAccess {
        bodies: hook.bodies,
        _scope: PhantomData,
    };
    hook.callback.on_slice(dt, access);
}

impl Drop for FlagWorld {
    fn drop(&mut self) {
        let _guard = system_lock();
        // SAFETY:
        // Ownership: the pointers were created in `open` and this is the one
        // destroy. The listener is cleared before the system, so a destroy
        // does not call back into the sink. The system destroys its bodies
        // and the layer tables. The body interface is not destroyed on its own.
        // Lifetime: the pointers are not used after these calls. The sink is
        // dropped after them, with the fields.
        // Threading: `system_lock` is held. Workers are idle.
        // Bounds: each call takes one pointer.
        unsafe {
            JPH_PhysicsSystem_SetContactListener(self.system, std::ptr::null_mut());
            JPH_ContactListener_Destroy(self.listener);
            JPH_PhysicsSystem_Destroy(self.system);
            JPH_JobSystem_Destroy(self.jobs);
            JPH_TempAllocator_Destroy(self.temp);
        }
    }
}

fn pair_cap(max_bodies: u32) -> u32 {
    u32::try_from(u64::from(max_bodies).saturating_mul(4))
        .unwrap_or(u32::MAX)
        .clamp(16, 65_536)
}

/// Builds the world. The caller holds [`system_lock`] and has initialised Jolt.
///
/// The caller's `unsafe` block documents this function. The operations stay
/// inside the `unsafe fn` rather than in a second block.
unsafe fn open_world(
    max_bodies: u32,
    gravity_z: f32,
    config: &crate::JoltConfig,
) -> Result<FlagWorld, NativeError> {
    let jobs = JPH_JobSystemThreadPool_Create(&JobSystemThreadPoolConfig {
        maxJobs: 2048,
        maxBarriers: 8,
        numThreads: 2,
    });
    if jobs.is_null() {
        return Err(NativeError::System);
    }
    let pair = JPH_ObjectLayerPairFilterTable_Create(REGION_LAYERS);
    if pair.is_null() {
        JPH_JobSystem_Destroy(jobs);
        return Err(NativeError::Layers);
    }
    for left in 0..REGION_LAYERS {
        for right in left..REGION_LAYERS {
            if should_collide(left, right) {
                JPH_ObjectLayerPairFilterTable_EnableCollision(pair, left, right);
            }
        }
    }
    let broad = JPH_BroadPhaseLayerInterfaceTable_Create(REGION_LAYERS, REGION_BROAD);
    if broad.is_null() {
        JPH_ObjectLayerPairFilter_Destroy(pair);
        JPH_JobSystem_Destroy(jobs);
        return Err(NativeError::Layers);
    }
    for layer in 0..REGION_LAYERS {
        JPH_BroadPhaseLayerInterfaceTable_MapObjectToBroadPhaseLayer(
            broad,
            layer,
            broad_phase(layer),
        );
    }
    let versus =
        JPH_ObjectVsBroadPhaseLayerFilterTable_Create(broad, REGION_BROAD, pair, REGION_LAYERS);
    if versus.is_null() {
        JPH_BroadPhaseLayerInterface_Destroy(broad);
        JPH_ObjectLayerPairFilter_Destroy(pair);
        JPH_JobSystem_Destroy(jobs);
        return Err(NativeError::Layers);
    }
    let settings = JPH_PhysicsSystemSettings {
        maxBodies: max_bodies,
        numBodyMutexes: 0,
        maxBodyPairs: pair_cap(max_bodies),
        maxContactConstraints: pair_cap(max_bodies).min(16_384),
        _padding: 0,
        broadPhaseLayerInterface: broad,
        objectLayerPairFilter: pair,
        objectVsBroadPhaseLayerFilter: versus,
    };
    let system = JPH_PhysicsSystem_Create(&settings);
    if system.is_null() {
        JPH_ObjectVsBroadPhaseLayerFilter_Destroy(versus);
        JPH_BroadPhaseLayerInterface_Destroy(broad);
        JPH_ObjectLayerPairFilter_Destroy(pair);
        JPH_JobSystem_Destroy(jobs);
        return Err(NativeError::System);
    }
    let temp = JPH_TempAllocator_Create(8 * 1024 * 1024);
    if temp.is_null() {
        JPH_PhysicsSystem_Destroy(system);
        JPH_JobSystem_Destroy(jobs);
        return Err(NativeError::System);
    }
    let gravity = JPH_Vec3 {
        x: 0.0,
        y: 0.0,
        z: gravity_z,
    };
    JPH_PhysicsSystem_SetGravity(system, &gravity);
    let mut settings = std::mem::MaybeUninit::uninit();
    oxijolt_sys::JPH_PhysicsSystem_GetPhysicsSettings(system, settings.as_mut_ptr());
    let mut settings = settings.assume_init();
    if config.velocity_iterations > 0 {
        settings.numVelocitySteps = config.velocity_iterations as u32;
    }
    if config.position_iterations > 0 {
        settings.numPositionSteps = config.position_iterations as u32;
    }
    settings.speculativeContactDistance = config.speculative_contact_distance;
    settings.pointVelocitySleepThreshold = config.sleep_velocity_threshold;
    oxijolt_sys::JPH_PhysicsSystem_SetPhysicsSettings(system, &mut settings);
    let bodies = JPH_PhysicsSystem_GetBodyInterface(system);
    if bodies.is_null() {
        JPH_TempAllocator_Destroy(temp);
        JPH_PhysicsSystem_Destroy(system);
        JPH_JobSystem_Destroy(jobs);
        return Err(NativeError::System);
    }
    let sink = Box::new(ContactSink::Log(ContactLog::new()));
    let listener = new_contact_listener(&sink);
    if listener.is_null() {
        JPH_TempAllocator_Destroy(temp);
        JPH_PhysicsSystem_Destroy(system);
        JPH_JobSystem_Destroy(jobs);
        return Err(NativeError::System);
    }
    JPH_PhysicsSystem_SetContactListener(system, listener);
    Ok(FlagWorld {
        two_sided_meshes: false,
        system,
        bodies,
        temp,
        jobs,
        listener,
        sink,
    })
}

/// Adds one box. The caller is the physics thread and `bodies` is live.
///
/// The caller's `unsafe` block documents this function. The operations stay
/// inside the `unsafe fn` rather than in a second block.
unsafe fn add_box(bodies: *mut JPH_BodyInterface, body: &BoxBody) -> u32 {
    let half = JPH_Vec3 {
        x: body.half[0],
        y: body.half[1],
        z: body.half[2],
    };
    let shape = JPH_BoxShape_Create(&half, convex_radius(body.half));
    if shape.is_null() {
        return INVALID_BODY;
    }
    let position = JPH_Vec3 {
        x: body.position[0],
        y: body.position[1],
        z: body.position[2],
    };
    let rotation = native_rotation(body.rotation).unwrap_or(JPH_Quat {
        x: 0.0,
        y: 0.0,
        z: 0.0,
        w: 1.0,
    });
    let motion = match body.motion {
        1 => JPH_MotionType_Kinematic,
        2 => JPH_MotionType_Dynamic,
        _ => JPH_MotionType_Static,
    };
    let settings = JPH_BodyCreationSettings_Create3(
        shape as *const JPH_Shape,
        &position,
        &rotation,
        motion,
        body.layer,
    );
    if settings.is_null() {
        JPH_Shape_Destroy(shape as *mut JPH_Shape);
        return INVALID_BODY;
    }
    // The simulator adds a prim with the wood contact material (Harness.AsSimulatorAdds).
    oxijolt_sys::JPH_BodyCreationSettings_SetFriction(settings, 0.6);
    oxijolt_sys::JPH_BodyCreationSettings_SetRestitution(settings, 0.5);
    if body.sensor {
        JPH_BodyCreationSettings_SetIsSensor(settings, true);
    }
    // A static body has no motion properties and cannot later become dynamic.
    // A physical prim is created movable so a size hold can make it kinematic.
    if body.motion != 0 {
        JPH_BodyCreationSettings_SetAllowDynamicOrKinematic(settings, true);
    }
    if body.motion != 0 && body.damping.is_finite() {
        JPH_BodyCreationSettings_SetLinearDamping(settings, body.damping);
    }
    if body.motion != 0 && body.velocity.iter().all(|component| component.is_finite()) {
        let velocity = JPH_Vec3 {
            x: body.velocity[0],
            y: body.velocity[1],
            z: body.velocity[2],
        };
        JPH_BodyCreationSettings_SetLinearVelocity(settings, &velocity);
    }
    // Pin9 copies `_rotationalVelocity` into `BodyDesc.AngularVelocity` on
    // recreate (`JoltPrim.cs` 574). A static body has no motion properties.
    if body.motion != 0 && body.angular.iter().all(|component| component.is_finite()) {
        let angular = JPH_Vec3 {
            x: body.angular[0],
            y: body.angular[1],
            z: body.angular[2],
        };
        JPH_BodyCreationSettings_SetAngularVelocity(settings, &angular);
    }
    let id = JPH_BodyInterface_CreateAndAddBody(bodies, settings, JPH_Activation_DontActivate);
    JPH_BodyCreationSettings_Destroy(settings);
    JPH_Shape_Destroy(shape as *mut JPH_Shape);
    id
}

/// `ShouldCollide`. Query and parked layers never collide. A phantom touches
/// terrain only. Moving-static uses the static row. Checked cell by cell
/// against Pin9 `JoltPhysicsBackend.ShouldCollide`.
fn should_collide(mut a: JPH_ObjectLayer, mut b: JPH_ObjectLayer) -> bool {
    if a == LAYER_QUERY || b == LAYER_QUERY || a == LAYER_PARKED || b == LAYER_PARKED {
        return false;
    }
    if a == LAYER_PHANTOM || b == LAYER_PHANTOM {
        return a == LAYER_TERRAIN || b == LAYER_TERRAIN;
    }
    if a == LAYER_MOVING_STATIC {
        a = LAYER_STATIC;
    }
    if b == LAYER_MOVING_STATIC {
        b = LAYER_STATIC;
    }
    if a > b {
        std::mem::swap(&mut a, &mut b);
    }
    matches!(
        (a, b),
        (LAYER_TERRAIN, LAYER_DYNAMIC)
            | (LAYER_TERRAIN, LAYER_AVATAR)
            | (LAYER_TERRAIN, LAYER_DEBRIS)
            | (LAYER_STATIC, LAYER_DYNAMIC)
            | (LAYER_STATIC, LAYER_AVATAR)
            | (LAYER_STATIC, LAYER_SENSOR)
            | (LAYER_STATIC, LAYER_DEBRIS)
            | (LAYER_DYNAMIC, LAYER_DYNAMIC)
            | (LAYER_DYNAMIC, LAYER_AVATAR)
            | (LAYER_DYNAMIC, LAYER_SENSOR)
            | (LAYER_DYNAMIC, LAYER_DEBRIS)
            | (LAYER_AVATAR, LAYER_AVATAR)
            | (LAYER_AVATAR, LAYER_SENSOR)
            | (LAYER_AVATAR, LAYER_DEBRIS)
    )
}

fn broad_phase(layer: JPH_ObjectLayer) -> JPH_BroadPhaseLayer {
    match layer {
        LAYER_TERRAIN | LAYER_STATIC => BROAD_NON_MOVING,
        LAYER_SENSOR => BROAD_SENSOR,
        _ => BROAD_MOVING,
    }
}

/// `CollisionStepsAt`. Rate 0 uses the shipped 6. A positive rate keeps each
/// solver step at or under 1/60 s and at least `PhysicsStepCollisionSteps`.
pub(crate) fn collision_steps_at(step_rate: f32, configured: i32, fixed: i32) -> i32 {
    if step_rate > 0.0 {
        let ratio = 60.0_f32 / step_rate - 0.001;
        (f64::from(ratio).ceil() as i32).max(fixed)
    } else {
        configured
    }
}

fn job_threads() -> i32 {
    let processors = match std::thread::available_parallelism() {
        Ok(count) => count.get(),
        Err(_) => 1,
    };
    let auto = processors.saturating_sub(1).max(1);
    // `clamp` keeps this inside 1..=4, so the cast cannot truncate.
    #[allow(clippy::cast_possible_truncation)]
    {
        auto.clamp(1, 4) as i32
    }
}

fn max_angular_speed() -> f32 {
    0.25 * std::f32::consts::PI * 60.0
}

/// `CreateBoxShape`: `MathF.Max(0, MathF.Min(DefaultConvexRadius, minHalf * 0.1f))`.
///
/// Equal to the C# value when no extent is NaN, infinities included. A NaN
/// extent, where .NET's `MathF.Min` would carry the NaN into the shape, gives 0.
fn convex_radius(half: [f32; 3]) -> f32 {
    if half.iter().any(|h| h.is_nan()) {
        return 0.0;
    }
    let min_half = half[0].min(half[1]).min(half[2]);
    (min_half * 0.1).clamp(0.0, DEFAULT_CONVEX_RADIUS)
}

fn dot(a: JPH_Vec3, b: JPH_Vec3) -> f32 {
    a.x * b.x + a.y * b.y + a.z * b.z
}

fn zero_vec() -> JPH_Vec3 {
    JPH_Vec3 {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    }
}

fn identity_quat() -> JPH_Quat {
    JPH_Quat {
        x: 0.0,
        y: 0.0,
        z: 0.0,
        w: 1.0,
    }
}

fn quarter_turn_x() -> JPH_Quat {
    let half = std::f32::consts::FRAC_PI_2 * 0.5;
    let sine = half.sin();
    JPH_Quat {
        x: sine,
        y: 0.0,
        z: 0.0,
        w: half.cos(),
    }
}

fn mass_properties(mass: f32) -> JPH_MassProperties {
    let zero = JPH_Vec4 {
        x: 0.0,
        y: 0.0,
        z: 0.0,
        w: 0.0,
    };
    JPH_MassProperties {
        mass,
        inertia: JPH_Mat4 { column: [zero; 4] },
    }
}

fn zero_physics_settings() -> JPH_PhysicsSettings {
    JPH_PhysicsSettings {
        maxInFlightBodyPairs: 0,
        stepListenersBatchSize: 0,
        stepListenerBatchesPerJob: 0,
        baumgarte: 0.0,
        speculativeContactDistance: 0.0,
        penetrationSlop: 0.0,
        linearCastThreshold: 0.0,
        linearCastMaxPenetration: 0.0,
        manifoldTolerance: 0.0,
        maxPenetrationDistance: 0.0,
        bodyPairCacheMaxDeltaPositionSq: 0.0,
        bodyPairCacheCosMaxDeltaRotationDiv2: 0.0,
        contactNormalCosMaxDeltaRotation: 0.0,
        contactPointPreserveLambdaMaxDistSq: 0.0,
        numVelocitySteps: 0,
        numPositionSteps: 0,
        minVelocityForRestitution: 0.0,
        timeBeforeSleep: 0.0,
        pointVelocitySleepThreshold: 0.0,
        deterministicSimulation: false,
        constraintWarmStart: false,
        useBodyPairContactCache: false,
        useManifoldReduction: false,
        useLargeIslandSplitter: false,
        allowSleeping: false,
        checkActiveEdges: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Held on the calling thread for a whole Jolt test. The physics thread
    /// does not take it, so the wait cannot deadlock with [`system_lock`].
    fn hold_jolt() -> MutexGuard<'static, ()> {
        static LOCK: Mutex<()> = Mutex::new(());
        LOCK.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[test]
    fn one_physics_system_is_created_and_dropped() {
        let _hold = hold_jolt();
        assert_eq!(JOLT_VERSION, "5.6.0");
        assert_eq!(JOLT_COMMIT, "e77f175595e64cb44218cc9d9d56fc365ad0e36a");
        assert_eq!(JOLTC_COMMIT, "886e088675bae3a086f8318c7803f8ee962c2f2c");
        assert_eq!(JOLTC_EXT_REVISION, "30");

        let physics = crate::thread::Physics::for_frame(0.0909).expect("physics thread");
        assert!(matches!(PhysicsSystem::new(), Err(NativeError::OffThread)));
        physics
            .create_and_drop_system()
            .expect("create on the physics thread");
    }

    /// Pose fields the two drop recordings share. `steps` is the count, not a float.
    struct RecordedPose {
        steps: i32,
        active: bool,
        position: [u32; 3],
        velocity: [u32; 3],
        angular: [u32; 3],
        rotation: [u32; 4],
    }

    fn fixture(rel: &str) -> std::path::PathBuf {
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures")
            .join(rel)
    }

    fn parse_samples(text: &str) -> Vec<RecordedPose> {
        let mut out = Vec::new();
        for line in text.lines() {
            if !line.starts_with("i=") {
                continue;
            }
            let mut steps = None;
            let mut position = [None; 3];
            let mut velocity = [None; 3];
            let mut angular = [None; 3];
            let mut rotation = [None; 4];
            for token in line.split_whitespace() {
                let Some((name, value)) = token.split_once('=') else {
                    continue;
                };
                if name == "steps" {
                    steps = value.parse::<i32>().ok();
                    continue;
                }
                let Some(bits) = u32::from_str_radix(value, 16).ok() else {
                    continue;
                };
                match name {
                    "px" => position[0] = Some(bits),
                    "py" => position[1] = Some(bits),
                    "pz" => position[2] = Some(bits),
                    "vx" => velocity[0] = Some(bits),
                    "vy" => velocity[1] = Some(bits),
                    "vz" => velocity[2] = Some(bits),
                    "wx" => angular[0] = Some(bits),
                    "wy" => angular[1] = Some(bits),
                    "wz" => angular[2] = Some(bits),
                    "qx" => rotation[0] = Some(bits),
                    "qy" => rotation[1] = Some(bits),
                    "qz" => rotation[2] = Some(bits),
                    "qw" => rotation[3] = Some(bits),
                    _ => {}
                }
            }
            out.push(RecordedPose {
                steps: steps.expect("steps"),
                active: line
                    .split_whitespace()
                    .find_map(|t| t.strip_prefix("awake="))
                    .expect("awake")
                    == "1",
                position: position.map(|slot| slot.expect("position")),
                velocity: velocity.map(|slot| slot.expect("velocity")),
                angular: angular.map(|slot| slot.expect("angular")),
                rotation: rotation.map(|slot| slot.expect("rotation")),
            });
        }
        out
    }

    fn assert_poses(label: &str, got: &[SceneBodyState], want: &[RecordedPose], calls: &[String]) {
        assert_eq!(
            got.len(),
            want.len(),
            "{label} sample count\n{}",
            calls.join("\n")
        );
        // Free fall only ever lowers vz, so the first recorded sample whose vz
        // rises is the landing: from there on the contact law has run, and its
        // `MathF.Log` comes from the platform's libm. D150 pins those bits on
        // Linux x64 only, so other hosts compare free flight bit for bit and
        // stop at the landing.
        let landed = want
            .windows(2)
            .position(|pair| {
                f32::from_bits(pair[1].velocity[2]) > f32::from_bits(pair[0].velocity[2])
            })
            .map_or(want.len(), |before| before + 1);
        let compared = if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
            want.len()
        } else {
            landed
        };
        for (index, (sample, recorded)) in got.iter().zip(want).take(compared).enumerate() {
            let fields = [
                ("active", sample.active as u32, recorded.active as u32),
                ("px", sample.position[0].to_bits(), recorded.position[0]),
                ("py", sample.position[1].to_bits(), recorded.position[1]),
                ("pz", sample.position[2].to_bits(), recorded.position[2]),
                ("vx", sample.velocity[0].to_bits(), recorded.velocity[0]),
                ("vy", sample.velocity[1].to_bits(), recorded.velocity[1]),
                ("vz", sample.velocity[2].to_bits(), recorded.velocity[2]),
                ("wx", sample.angular[0].to_bits(), recorded.angular[0]),
                ("wy", sample.angular[1].to_bits(), recorded.angular[1]),
                ("wz", sample.angular[2].to_bits(), recorded.angular[2]),
                ("qx", sample.rotation[0].to_bits(), recorded.rotation[0]),
                ("qy", sample.rotation[1].to_bits(), recorded.rotation[1]),
                ("qz", sample.rotation[2].to_bits(), recorded.rotation[2]),
                ("qw", sample.rotation[3].to_bits(), recorded.rotation[3]),
            ];
            for (name, actual, expected) in fields {
                assert_eq!(
                    actual,
                    expected,
                    "{label} sample {index} {name}: got {actual:08X} want {expected:08X}\n{}",
                    calls.join("\n")
                );
            }
        }
    }

    #[test]
    fn stepped_drop_matches_both_recordings() {
        let _hold = hold_jolt();
        let recorded = parse_samples(
            &std::fs::read_to_string(fixture("jolt-record/drop/samples.txt"))
                .expect("record samples"),
        );
        let matched_text =
            std::fs::read_to_string(fixture("jolt-matched/drop.json")).expect("matched drop");
        let doc: serde_json::Value = serde_json::from_str(&matched_text).expect("matched json");
        let matched = parse_samples(
            doc["channels"]["samples.txt"]
                .as_str()
                .expect("matched samples channel"),
        );
        assert_eq!(recorded.len(), 31);
        assert!(recorded.iter().all(|sample| sample.steps == 1));
        assert_eq!(matched.len(), 29);
        assert_eq!(matched.iter().map(|sample| sample.steps).sum::<i32>(), 118);

        for (rate, trace) in [(0, &recorded), (45, &matched)] {
            let dt = 1.0 / HEARTBEAT_HZ as f32;
            let config =
                ferroan_config::Config::parse(&format!("[Jolt]\nPhysicsStepRate = {rate}"))
                    .unwrap();
            let physics = crate::Physics::start(&config, dt).expect("physics");
            physics.set_scene_terrain(&level_map(25.0)).unwrap();
            physics.heartbeat(f64::from(dt)).unwrap();
            physics
                .add_scene_box([0.5; 3], [128.0, 128.0, 30.5], true, 1.0)
                .unwrap();
            let mut samples = Vec::new();
            for recorded in trace {
                let step = physics.heartbeat(f64::from(dt)).unwrap();
                assert_eq!(step.count, recorded.steps);
                samples.push(physics.scene_dynamic_bodies().unwrap()[0]);
            }
            assert_poses("worker drop", &samples, trace, &[]);
            for _ in 0..130 {
                physics.heartbeat(f64::from(dt)).unwrap();
            }
            assert!(!physics.scene_dynamic_bodies().unwrap()[0].active);
        }
    }

    /// `[Jolt] Gravity` and `MaxBodies` reach the worker's scene, as Pin9's
    /// `ToBackendSettings` gives them to the backend (`scene-settings.txt`).
    /// Gravity 0 holds the box still. Gravity -3.5 lands it at beat 19 and
    /// rebounds through the contact law's pull. A two-body table holds the
    /// terrain and one box and refuses the other two.
    #[test]
    fn worker_scene_takes_the_configured_gravity_and_body_table() {
        let _hold = hold_jolt();
        let recording = include_str!("../../../fixtures/jolt-record/scene-settings.txt");
        let dt = 1.0 / HEARTBEAT_HZ as f32;
        let field =
            f32::from_bits(u32::from_str_radix(fixture_word(recording, "field_z"), 16).unwrap());
        let start =
            f32::from_bits(u32::from_str_radix(fixture_word(recording, "start_z"), 16).unwrap());
        for name in ["still", "low"] {
            let case = recording
                .split(&format!("case {name}\n"))
                .nth(1)
                .unwrap()
                .split("case ")
                .next()
                .unwrap();
            let gravity =
                f32::from_bits(u32::from_str_radix(fixture_word(case, "gravity_z"), 16).unwrap());
            let ini = format!("[Jolt]\nGravity = {gravity}\nPhysicsStepRate = 45\n");
            let config = ferroan_config::Config::parse(&ini).unwrap();
            let physics = crate::Physics::start(&config, dt).expect("physics");
            physics.set_scene_terrain(&level_map(field)).unwrap();
            physics
                .add_scene_box([0.5; 3], [128.0, 128.0, start], true, 1.0)
                .unwrap();
            let mut samples = vec![physics.scene_dynamic_bodies().unwrap()[0]];
            let beats: usize = fixture_word(case, "beats").parse().unwrap();
            for _ in 0..beats {
                physics.heartbeat(f64::from(dt)).unwrap();
                samples.push(physics.scene_dynamic_bodies().unwrap()[0]);
            }
            // The first recorded beat moving up: from there on the contact has run.
            let landed = case
                .lines()
                .filter(|row| row.starts_with("beat "))
                .find_map(|row| {
                    let words: Vec<_> = row.split_whitespace().collect();
                    let vz = f32::from_bits(u32::from_str_radix(words[13], 16).unwrap());
                    (vz > 0.0).then(|| words[1].parse::<usize>().unwrap())
                });
            assert_eq!(landed.is_some(), name == "low");
            for row in case.lines().filter(|row| row.starts_with("beat ")) {
                let words: Vec<_> = row.split_whitespace().collect();
                let beat: usize = words[1].parse().unwrap();
                let field = |key| {
                    let i = words.iter().position(|&w| w == key).unwrap();
                    u32::from_str_radix(words[i + 1], 16).unwrap()
                };
                let want = (["px", "py", "pz"].map(field), ["vx", "vy", "vz"].map(field));
                let state = &samples[beat];
                // The rebound goes through the contact law's MathF.Log; D150
                // pins those bits on Linux x64. Free flight is exact everywhere.
                if landed.is_some_and(|first| beat >= first) {
                    for axis in 0..3 {
                        assert!(
                            (state.position[axis] - f32::from_bits(want.0[axis])).abs() <= 0.001,
                            "{name} {row}: position {axis} was {}",
                            state.position[axis]
                        );
                        assert!(
                            (state.velocity[axis] - f32::from_bits(want.1[axis])).abs() <= 0.01,
                            "{name} {row}: velocity {axis} was {}",
                            state.velocity[axis]
                        );
                    }
                    #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
                    continue;
                }
                assert_eq!(bits3(state), want, "{name} {row}");
            }
        }

        let case = recording.split("case capacity\n").nth(1).unwrap();
        let max_bodies: i32 = fixture_word(case, "max_bodies").parse().unwrap();
        let counts = |key: &str| {
            let words: Vec<&str> = fixture_word(case, key).split_whitespace().collect();
            (
                words[1].parse::<usize>().unwrap(),
                words[3].parse::<u64>().unwrap(),
            )
        };
        let ini = format!("[Jolt]\nMaxBodies = {max_bodies}\nPhysicsStepRate = 45\n");
        let config = ferroan_config::Config::parse(&ini).unwrap();
        let physics = crate::Physics::start(&config, dt).expect("physics");
        let _refusals = crate::terrain::test_refusal_lock();
        let before = crate::terrain::test_refusals(ferroan_diag::PHYSICS_SCENE_BODIES);
        physics.set_scene_terrain(&level_map(field)).unwrap();
        assert_eq!(counts("terrain"), (1, 0));
        let stored: Vec<bool> = (0..3)
            .map(|i| {
                physics
                    .add_scene_box([0.5; 3], [64.0 + 32.0 * i as f32, 128.0, start], true, 1.0)
                    .is_ok()
            })
            .collect();
        let refused = crate::terrain::test_refusals(ferroan_diag::PHYSICS_SCENE_BODIES) - before;
        let accepted = stored.iter().filter(|kept| **kept).count();
        assert_eq!((1 + accepted, refused), counts("boxes"));
        physics.heartbeat(f64::from(dt)).unwrap();
        assert_eq!((1 + accepted, refused), counts("beat1"));
        let bodies = physics.scene_dynamic_bodies().unwrap();
        assert_eq!(bodies.len(), accepted);
        for row in case.lines().filter(|row| row.starts_with("box ")) {
            let words: Vec<_> = row.split_whitespace().collect();
            let index: usize = words[1].parse().unwrap();
            assert_eq!(stored[index], words[3] == "true", "{row}");
            if stored[index] {
                assert_eq!(
                    bodies[index].position[2].to_bits(),
                    u32::from_str_radix(words[5], 16).unwrap(),
                    "{row}"
                );
            }
        }
    }

    fn level_map(height: f32) -> Vec<f32> {
        vec![height; 256 * 256]
    }

    fn slope_map() -> Vec<f32> {
        let mut map = vec![0.0_f32; 256 * 256];
        for y in 0..256 {
            for x in 0..256 {
                map[y * 256 + x] = 10.0 + (x as f32) * 0.1;
            }
        }
        map
    }

    fn run_scene<T: Send + 'static>(
        work: impl FnOnce(&mut RegionScene) -> Result<T, NativeError> + Send + 'static,
    ) -> T {
        let physics = crate::thread::Physics::for_frame(0.0909).expect("physics thread");
        physics
            .on_thread(move || {
                let mut scene = RegionScene::new(SceneSettings::SHIPPED)?;
                work(&mut scene)
            })
            .expect("physics thread")
            .expect("scene")
    }

    fn step_more(scene: &mut RegionScene, heartbeats: usize) -> Vec<Vec<(SceneBodyState, bool)>> {
        let heartbeat = (1.0 / HEARTBEAT_HZ) as f32;
        let mut out = Vec::with_capacity(heartbeats);
        for _ in 0..heartbeats {
            scene.activate_more();
            scene.update(heartbeat, 6).expect("step");
            out.push(scene.read_more().expect("read"));
        }
        out
    }

    fn bits3(sample: &SceneBodyState) -> ([u32; 3], [u32; 3]) {
        (
            [
                sample.position[0].to_bits(),
                sample.position[1].to_bits(),
                sample.position[2].to_bits(),
            ],
            [
                sample.velocity[0].to_bits(),
                sample.velocity[1].to_bits(),
                sample.velocity[2].to_bits(),
            ],
        )
    }

    #[test]
    fn rest_slope_and_falling_match_their_recordings() {
        let _hold = hold_jolt();
        let heartbeat = (1.0 / HEARTBEAT_HZ) as f32;

        let falling = run_scene(move |scene| {
            add_falling_boxes(scene)?;
            let mut samples = vec![scene.read_more()?];
            samples.extend(step_more(scene, 45));
            Ok(samples)
        });
        check_falling(&falling);
        let rest = include_str!("../../../fixtures/jolt-record/rest.txt");
        let ground = run_scene(move |scene| {
            scene.set_height_map(&level_map(25.0))?;
            scene.update(heartbeat, 6)?;
            scene.add_wood_box([0.25, 0.25, 0.25], [128.0, 128.0, 26.25], true, 1.0)?;
            Ok(step_more(scene, 42))
        });
        compare_sleep(&ground, rest.split("case ground\n").nth(1).unwrap());

        let platform = run_scene(move |scene| {
            scene.set_height_map(&level_map(25.0))?;
            scene.update(heartbeat, 6)?;
            scene.add_wood_box([1.5, 1.5, 0.25], [128.0, 128.0, 27.75], false, 1.0)?;
            scene.add_wood_box([0.25, 0.25, 0.25], [128.0, 128.0, 29.25], true, 1.0)?;
            Ok(step_more(scene, 47))
        });
        compare_sleep(&platform, rest.split("case platform\n").nth(1).unwrap());

        let slope = run_scene(|scene| {
            scene.set_height_map(&slope_map())?;
            let ground = 10.0 + 80.0 * 0.1;
            scene.add_wood_box(
                [0.25, 0.25, 0.25],
                [80.0, 128.0, ground + 1.0 + 0.25],
                true,
                1.0,
            )?;
            Ok(step_more(scene, 66))
        });
        let recording = include_str!("../../../fixtures/jolt-record/slope.txt");
        let last = &slope[fixture_word(recording, "samples").parse::<usize>().unwrap() - 1][0];
        assert_eq!(
            bits3(&last.0),
            (
                fixture_bits(recording, "end_pos"),
                fixture_bits(recording, "end_vel")
            )
        );
        assert_eq!(last.1, fixture_word(recording, "end_active") == "1");
    }

    /// `rest-ground` and `rest-platform` past the sleep. The box is still
    /// asleep on the sample before the lift heartbeat. `LiftAtTime` then
    /// throws it with a non-push `AddForce(velocity * Mass)` before that
    /// heartbeat's step, and the first awake sample from the lift on is the
    /// recorded wake (`ContactScenarios.cs` 58-65 and 77-105,
    /// `RestingContactAndBounceTests.cs` 62-78 and 93-112).
    #[test]
    fn the_rest_lift_wakes_the_box_as_recorded() {
        let _hold = hold_jolt();
        let rest = include_str!("../../../fixtures/jolt-record/rest.txt");
        let heartbeat = (1.0 / HEARTBEAT_HZ) as f32;
        assert_eq!(
            fixture_word(rest, "heartbeat"),
            format!("{:08X}", heartbeat.to_bits())
        );
        assert_eq!(
            fixture_word(rest, "lift_s"),
            format!("{:08X}", 7.0f32.to_bits())
        );
        assert_eq!(fixture_word(rest, "physics_rate_hz"), "0");
        let cases: [(&str, bool, [f32; 3]); 2] = [
            ("ground", false, [0.0, 0.0, 4.0]),
            ("platform", true, [4.0, 0.0, 4.0]),
        ];
        for (name, platform, throw) in cases {
            let block = rest.split(&format!("case {name}\n")).nth(1).unwrap();
            let lift: usize = fixture_word(block, "lift_index").parse().unwrap();
            let wake: usize = fixture_word(block, "wake_index").parse().unwrap();
            let sleep: usize = fixture_word(block, "sleep_sample").parse().unwrap();
            assert!(sleep + 1 < lift && lift <= wake, "{name}: recorded order");
            let (samples, mass) = run_scene(move |scene| {
                scene.set_height_map(&level_map(25.0))?;
                scene.update(heartbeat, 6)?;
                let index = if platform {
                    scene.add_wood_box([1.5, 1.5, 0.25], [128.0, 128.0, 27.75], false, 1.0)?;
                    scene.add_wood_box([0.25, 0.25, 0.25], [128.0, 128.0, 29.25], true, 1.0)?
                } else {
                    scene.add_wood_box([0.25, 0.25, 0.25], [128.0, 128.0, 26.25], true, 1.0)?
                };
                let mut samples = step_more(scene, lift);
                let mass = scene.more_mass(index).ok_or(NativeError::Body)?;
                scene.add_force_more(index, throw.map(|v| v * mass), heartbeat)?;
                samples.extend(step_more(scene, wake + 1 - lift));
                Ok((samples, mass))
            });
            // `Mass` is the recorded density mass of the 0.5 m wood box.
            assert_eq!(mass.to_bits(), 1.25f32.to_bits(), "{name}: mass");
            assert!(!samples[sleep][0].1, "{name}: asleep at the sleep sample");
            assert!(
                !samples[lift - 1][0].1,
                "{name}: asleep on the sample before the lift"
            );
            let woke = (lift..samples.len())
                .find(|&i| samples[i][0].1)
                .unwrap_or_else(|| panic!("{name}: no wake after the lift"));
            assert_eq!(woke, wake, "{name}: wake index");
            assert_eq!(fixture_word(block, "active_at_wake"), "1");
            let state = &samples[wake][0].0;
            let position = fixture_bits(block, "wake_pos");
            let velocity = fixture_bits(block, "wake_vel");
            // D150 pins the solver bits on Linux x64. Elsewhere the wake is
            // inside the drop's 1 mm and 0.01 m/s.
            #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
            assert_eq!(bits3(state), (position, velocity), "{name}: wake");
            #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
            for axis in 0..3 {
                assert!(
                    (state.position[axis] - f32::from_bits(position[axis])).abs() <= 0.001,
                    "{name}: wake position {axis} was {}",
                    state.position[axis]
                );
                assert!(
                    (state.velocity[axis] - f32::from_bits(velocity[axis])).abs() <= 0.01,
                    "{name}: wake velocity {axis} was {}",
                    state.velocity[axis]
                );
            }
        }
    }

    /// P3.2e (Q114): the live field swap while the resting box exists, the water
    /// value as its own input, and the new field active after the old handle is
    /// released (`terrain-swap.txt`, Pin9). The box is the rest-ground box,
    /// asleep on the flat 25 m field. At the recorded beat `SetTerrain`
    /// (`JoltScene.cs` 3552-3615, backend 4542-4602) cooks the flat 22 m field,
    /// removes the held terrain body, creates the new body at the released
    /// handle's slot one generation up and destroys the old shapes, all before
    /// the next step touches the box. The box stays asleep above the new
    /// surface, the ray hits the new height at the new handle, the field the
    /// scene retains reads back as the padded new one and `TerrainHeightAt`
    /// over that field reads the old height before the swap and the new height
    /// after it, and the water reads back at 21.5 m; a non-finite water is
    /// refused, the stored level stays and the scene counts the refusal as the
    /// backend does.
    #[test]
    fn the_field_swap_replaces_the_terrain_under_a_resting_box() {
        let _hold = hold_jolt();
        let recording = include_str!("../../../fixtures/jolt-record/terrain-swap.txt");
        let heartbeat = (1.0 / HEARTBEAT_HZ) as f32;
        let hex = |word: &str| u32::from_str_radix(word, 16).expect("hex");
        let words3 = |text: &str, key: &str| -> [u32; 3] {
            let mut words = fixture_word(text, key).split_whitespace();
            std::array::from_fn(|_| hex(words.next().expect("word")))
        };
        let swap_beat: usize = fixture_word(recording, "swap_beat")
            .parse()
            .expect("swap beat");
        let sleep_index: usize = fixture_word(recording, "sleep_index")
            .parse()
            .expect("sleep");
        assert!(
            fixture_word(recording, "margin_beats")
                .parse::<usize>()
                .expect("margin")
                >= 11,
            "the box slept less than a second before the swap"
        );
        assert_eq!(fixture_word(recording, "sleeps_at_swap"), "1");
        assert_eq!(fixture_word(recording, "reads"), "2");
        assert_eq!(fixture_word(recording, "rate_hz"), "11");
        assert_eq!(fixture_word(recording, "physics_rate_hz"), "0");
        let new_ground = hex_f32(fixture_word(recording, "new_ground"));
        let water = hex_f32(fixture_word(recording, "water_value"));
        let old_ground = hex_f32(fixture_word(recording, "height_before"));
        let rest_pos = words3(recording, "rest_pos");
        let rest_vel = words3(recording, "rest_vel");
        let mut rest_quat_words = fixture_word(recording, "rest_quat").split_whitespace();
        let rest_quat: [u32; 4] =
            std::array::from_fn(|_| hex(rest_quat_words.next().expect("word")));
        let rest_awake: usize = fixture_word(recording, "rest_awake")
            .parse()
            .expect("rest awake");
        let body_before = hex(fixture_word(recording, "terrain_body_before"));
        let body_after = hex(fixture_word(recording, "terrain_body_after"));
        let height_before = hex(fixture_word(recording, "height_before"));
        let height_after = hex(fixture_word(recording, "height_after"));
        let field_edge: usize = fixture_word(recording, "field_edge").parse().expect("edge");
        let field_sha = fixture_word(recording, "field_sha").to_owned();
        let water_backend = hex(fixture_word(recording, "water_backend"));
        let water_nan_backend = hex(fixture_word(recording, "water_nan_backend"));
        let rejected_before: u64 = fixture_word(recording, "rejected_before")
            .parse()
            .expect("rejected before");
        let rejected_after: u64 = fixture_word(recording, "rejected_after")
            .parse()
            .expect("rejected after");
        assert_eq!(fixture_word(recording, "field_exact"), "1");
        assert_eq!(fixture_word(recording, "missing_before"), "false");
        assert_eq!(fixture_word(recording, "missing_after"), "false");
        assert_eq!(fixture_word(recording, "body_slot_reused"), "1");
        assert_eq!(field_edge, REGION_METRES + 1);
        assert_eq!(
            fixture_word(recording, "field_samples")
                .parse::<usize>()
                .expect("samples"),
            field_edge * field_edge
        );
        // The new terrain body takes the slot the released handle freed, one
        // generation up, as the handle table reuses it.
        assert_eq!(
            body_after,
            (body_before & 0x00FF_FFFF) | (((body_before >> 24) + 1) << 24)
        );
        let ray = |key: &str| -> (u32, u64, [u32; 3], [u32; 3], u32) {
            let mut words = fixture_word(recording, key).split_whitespace();
            assert_eq!(words.next(), Some("hit"));
            let body = hex(words.next().expect("body"));
            let user: u64 = words.next().expect("user").parse().expect("user");
            let mut point = [0; 3];
            let mut normal = [0; 3];
            for slot in &mut point {
                *slot = hex(words.next().expect("point"));
            }
            for slot in &mut normal {
                *slot = hex(words.next().expect("normal"));
            }
            let distance = hex(words.next().expect("distance"));
            assert!(words.next().is_none());
            (body, user, point, normal, distance)
        };
        let ray_before = ray("ray_before");
        let ray_after = ray("ray_after");
        // One line per post-swap heartbeat: `beat <k> pos <3> vel <3> quat <4> awake <n>`.
        type Beat = (usize, [u32; 3], [u32; 3], [u32; 4], usize);
        let beats: Vec<Beat> = recording
            .lines()
            .filter_map(|line| line.strip_prefix("beat "))
            .map(|line| {
                let words: Vec<&str> = line.split_whitespace().collect();
                assert_eq!(words.len(), 16, "{line}");
                assert_eq!(words[1], "pos");
                assert_eq!(words[5], "vel");
                assert_eq!(words[9], "quat");
                assert_eq!(words[14], "awake");
                let group = |from: usize, count: usize| -> Vec<u32> {
                    words[from..from + count]
                        .iter()
                        .map(|word| hex(word))
                        .collect()
                };
                let pos = group(2, 3);
                let vel = group(6, 3);
                let quat = group(10, 4);
                (
                    words[0].parse().expect("beat index"),
                    [pos[0], pos[1], pos[2]],
                    [vel[0], vel[1], vel[2]],
                    [quat[0], quat[1], quat[2], quat[3]],
                    words[15].parse().expect("awake"),
                )
            })
            .collect();
        assert_eq!(
            beats.len(),
            fixture_word(recording, "beats")
                .parse::<usize>()
                .expect("beats")
        );
        assert_eq!(beats.first().expect("first beat").0, swap_beat);
        assert!(beats.windows(2).all(|pair| pair[1].0 == pair[0].0 + 1));
        let beat_count = beats.len();

        let (
            rest,
            rest_active,
            sleep_sample,
            ray_run_before,
            ray_run_after,
            height_run_before,
            height_run_after,
            field_run,
            water_stored,
            rejected_run_before,
            rejected_run_after,
            post,
        ) = run_scene(move |scene| {
            scene.set_height_map(&level_map(old_ground))?;
            scene.update(heartbeat, 6)?;
            // The rest-ground box (`ContactScenarios.cs` 68-81 and 103-106):
            // the 0.5 m wood box 1 m above the ground at (128, 128).
            scene.add_wood_box(
                [0.25, 0.25, 0.25],
                [128.0, 128.0, old_ground + 1.25],
                true,
                1.0,
            )?;
            // The harness sleep watch: the first heartbeat at which the body
            // is asleep after it has been awake.
            let mut was_awake = false;
            let mut sleep_sample = None;
            let mut rest = None;
            for index in 0..swap_beat {
                scene.activate_more();
                scene.update(heartbeat, 6)?;
                let (state, active) = scene.read_more()?[0];
                if active {
                    was_awake = true;
                }
                if !active && was_awake && sleep_sample.is_none() {
                    sleep_sample = Some(index);
                }
                if index + 1 == swap_beat {
                    rest = Some((state, active));
                }
            }
            let (rest, rest_active) = rest.expect("the box existed");
            // The old surface at the old handle, before the swap, and the
            // height the scene reads from the field it holds.
            let ray_run_before = scene
                .ray_cast(
                    [128.0, 128.0, 5000.0],
                    [0.0, 0.0, -1.0],
                    10000.0,
                    QUERY_TERRAIN,
                )?
                .expect("the terrain ray hit");
            let height_run_before = scene.terrain_height_at(128.0, 128.0);
            // The swap: the new field under the resting box, and the water
            // value as its own input.
            scene.set_height_map(&level_map(new_ground))?;
            scene.set_water_height(water)?;
            // The scene-owned field the swap retained and the height read
            // from it: neither is rebuilt from the input map, so a swap
            // that kept a stale field fails here.
            let field_run = scene.terrain_field().to_vec();
            let height_run_after = scene.terrain_height_at(128.0, 128.0);
            let ray_run_after = scene
                .ray_cast(
                    [128.0, 128.0, 5000.0],
                    [0.0, 0.0, -1.0],
                    10000.0,
                    QUERY_TERRAIN,
                )?
                .expect("the terrain ray hit");
            // A non-finite water is refused and the stored level stays, and
            // the running scene counts the refusal as the backend counts it.
            let rejected_run_before = scene.rejected_non_finite();
            assert!(scene.set_water_height(f32::NAN).is_err());
            let rejected_run_after = scene.rejected_non_finite();
            let water_stored = scene.water_height();
            let mut post = Vec::with_capacity(beat_count);
            for _ in 0..beat_count {
                scene.activate_more();
                scene.update(heartbeat, 6)?;
                post.push(scene.read_more()?[0]);
            }
            Ok((
                rest,
                rest_active,
                sleep_sample,
                ray_run_before,
                ray_run_after,
                height_run_before,
                height_run_after,
                field_run,
                water_stored,
                rejected_run_before,
                rejected_run_after,
                post,
            ))
        });

        // The sleep and the rest pose: the box slept before the swap heartbeat,
        // as the recording watched it. The exact sleep tick is matched-build
        // evidence (D150): it rides the platform's contact law, so an
        // implementation that sleeps a heartbeat either side still matches
        // every ray and post-swap sample. Off the matched recording the plan's
        // deadline is the claim (PHASE3-PHYSICS.md, the rest channel): sleep is
        // required before the reference scenario's lift deadline — a full
        // second of margin before the swap — not at the same tick.
        if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
            assert_eq!(sleep_sample, Some(sleep_index - 1));
        }
        let slept = sleep_sample.expect("the box slept before the swap");
        assert!(swap_beat - slept >= 11);
        assert_eq!(
            [
                rest.position[0].to_bits(),
                rest.position[1].to_bits(),
                rest.position[2].to_bits()
            ],
            rest_pos,
            "rest position"
        );
        assert_eq!(
            [
                rest.velocity[0].to_bits(),
                rest.velocity[1].to_bits(),
                rest.velocity[2].to_bits()
            ],
            rest_vel,
            "rest velocity"
        );
        // The rest rotation carries the landing's contact-law residual, whose
        // platform logarithm D150 pins on linux-x64 only (`assert_poses`). The
        // sleep pose's position and velocity are exact on every host, as
        // `compare_sleep` compares them.
        if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
            assert_eq!(
                [
                    rest.rotation[0].to_bits(),
                    rest.rotation[1].to_bits(),
                    rest.rotation[2].to_bits(),
                    rest.rotation[3].to_bits()
                ],
                rest_quat,
                "rest rotation"
            );
        }
        assert_eq!(rest_active as usize, rest_awake, "rest awake count");
        // The rays: the old surface at the old handle, then the new surface at
        // the new handle. The new field is active after the old handle released.
        for (run, want, label) in [
            (&ray_run_before, ray_before, "before"),
            (&ray_run_after, ray_after, "after"),
        ] {
            assert_eq!(run.body, want.0, "{label} ray body handle");
            assert_eq!(run.user_data, want.1, "{label} ray user data");
            assert_eq!(
                [
                    run.point[0].to_bits(),
                    run.point[1].to_bits(),
                    run.point[2].to_bits()
                ],
                want.2,
                "{label} ray point"
            );
            assert_eq!(
                [
                    run.normal[0].to_bits(),
                    run.normal[1].to_bits(),
                    run.normal[2].to_bits()
                ],
                want.3,
                "{label} ray normal"
            );
            assert_eq!(run.distance.to_bits(), want.4, "{label} ray distance");
        }
        assert_eq!(
            ray_run_before.body, body_before,
            "the old handle is the old body"
        );
        assert_eq!(
            ray_run_after.body, body_after,
            "the new handle is the new body"
        );
        // The stored field is read back from the scene, not rebuilt from the
        // input: the swap retains the padded new map it cooked
        // (`JoltScene.cs` 3592-3595), and `TerrainHeightAt` over the
        // scene-owned field reads the old height before and the new after. A
        // swap that kept a stale field fails the digest or the height here.
        assert_eq!(
            field_run.len(),
            field_edge * field_edge,
            "the retained field is the padded square"
        );
        let mut hasher = sha2::Sha256::new();
        for sample in &field_run {
            hasher.update(sample.to_le_bytes());
        }
        use sha2::Digest;
        let sha: String = hasher
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02X}"))
            .collect();
        assert_eq!(sha, field_sha, "the stored field is the padded new map");
        assert_eq!(
            height_run_before.to_bits(),
            height_before,
            "TerrainHeightAt before the swap"
        );
        assert_eq!(
            height_run_after.to_bits(),
            height_after,
            "TerrainHeightAt after the swap"
        );
        // The water: the stored level reads back at the value set, and the
        // refused non-finite value left it there.
        assert_eq!(water_stored.to_bits(), water.to_bits(), "the stored water");
        assert_eq!(
            water_stored.to_bits(),
            water_backend,
            "the recorded backend level"
        );
        assert_eq!(
            water_nan_backend, water_backend,
            "the refused value kept the level"
        );
        // The refusal counter on the running scene: the recording reads
        // `RejectedNonFinite` before and after the non-finite water, and the
        // oracle checks the backend counted it exactly once. The scene counts
        // the same refusal while keeping the stored height.
        assert_eq!(
            rejected_run_before, rejected_before,
            "the refused count before the swap"
        );
        assert_eq!(
            rejected_run_after,
            rejected_before + 1,
            "the non-finite water was counted once"
        );
        assert_eq!(
            rejected_run_after, rejected_after,
            "the refused count after the swap"
        );
        // The post-swap heartbeats. A box the swap never woke is not integrated,
        // so its frozen sleep pose reads the same on every host; the rotation
        // residual rides the platform logarithm and stays a linux-x64 claim. A
        // box that woke goes through the contact solver, which D150 pins on
        // linux-x64 only, and the other hosts take the drop's envelope.
        let woke = fixture_word(recording, "woke_after");
        let exact_rotation = cfg!(all(target_os = "linux", target_arch = "x86_64"));
        for (index, want) in beats.iter().enumerate() {
            let (state, active) = &post[index];
            let beat = swap_beat + index;
            assert_eq!(beat, want.0, "beat index");
            if woke == "none" || exact_rotation {
                assert_eq!(
                    [
                        state.position[0].to_bits(),
                        state.position[1].to_bits(),
                        state.position[2].to_bits()
                    ],
                    want.1,
                    "beat {beat} position"
                );
                assert_eq!(
                    [
                        state.velocity[0].to_bits(),
                        state.velocity[1].to_bits(),
                        state.velocity[2].to_bits()
                    ],
                    want.2,
                    "beat {beat} velocity"
                );
                if exact_rotation {
                    assert_eq!(
                        [
                            state.rotation[0].to_bits(),
                            state.rotation[1].to_bits(),
                            state.rotation[2].to_bits(),
                            state.rotation[3].to_bits()
                        ],
                        want.3,
                        "beat {beat} rotation"
                    );
                }
                assert_eq!(*active as usize, want.4, "beat {beat} awake count");
            } else {
                for axis in 0..3 {
                    assert!(
                        (state.position[axis] - f32::from_bits(want.1[axis])).abs() <= 0.001,
                        "beat {beat} position {axis} was {}",
                        state.position[axis]
                    );
                    assert!(
                        (state.velocity[axis] - f32::from_bits(want.2[axis])).abs() <= 0.01,
                        "beat {beat} velocity {axis} was {}",
                        state.velocity[axis]
                    );
                }
            }
        }
        if woke == "none" {
            assert!(post.iter().all(|(_, active)| !*active));
        } else if exact_rotation {
            let index: usize = woke.parse().expect("wake index");
            let first = post
                .iter()
                .position(|(_, active)| *active)
                .expect("the box woke");
            // C# watches the wake on the input after the step, so the
            // recorded heartbeat is the first awake beat plus one.
            assert_eq!(
                index,
                swap_beat + first + 1,
                "the box woke on the recorded heartbeat"
            );
        }
    }

    /// P3.2e (Q114): the refusal of `set_height_map`'s `add_static_body`,
    /// driven on a real scene. The Pin9 recording
    /// `fixtures/jolt-record/terrain-refusal.txt` (`case filled`) pins the
    /// engine policy the branch follows: a table already at `MaxBodies`
    /// refuses the terrain body — `failures_first` 1, `missing_first` true,
    /// the live count unchanged at `filled` — and the next `SetTerrain` is
    /// refused the same way (`failures_swap` 2), because a refused attempt
    /// leaves no terrain body behind. The oracle fills the backend's table
    /// with `CreateBody` boxes past any terrain slot (`RecordOracle.cs`
    /// `AppendTerrainCase`); this test fills the scene's table the same way,
    /// because the scene's own box admission reserves the terrain slot
    /// (`physics.scene-bodies`) and can never fill it.
    ///
    /// The branch's guarantees here: both attempts report the engine's
    /// refusal, the scene is left with `terrain_body == INVALID_BODY`, no
    /// shape pair and no handle for the refused body — C# records nothing
    /// against the invalid id either (`JoltPhysicsBackend.cs` 4573-4582) —
    /// the retained water is untouched, and the refusals retain the refused
    /// map's padded field: Pin9's `SetTerrain` stores `_terrainField` and
    /// `_terrainFieldM` after the body attempt and before it releases the
    /// previous shape, whichever way the attempt went (`JoltScene.cs`
    /// 3585-3595), so `TerrainHeightAt` reads the refused map — the padded
    /// square, and the second refusal's 22.0 — where a dropped field would
    /// read 0. A refusal with a
    /// previous pair cannot be driven: a held terrain body's slot is freed
    /// before the new body is created and the new body always takes it — the
    /// swap recording's `body_slot_reused 1` pins that reuse — so the
    /// previous-pair release the branch carries (`JoltScene.cs` 3596-3600)
    /// is the C# order's defense, reached only when the engine refuses a
    /// create the freed slot should have covered. In the reachable state the
    /// previous pair is null and the refused attempt's pair is destroyed
    /// inside the branch; a pure leak is not observable in a process, and a
    /// double destroy aborts under glibc's double-free detection (the
    /// vendored Jolt builds without asserts), so the refusals running to
    /// completion and the scene recovering afterwards are the observable
    /// checks.
    #[test]
    fn a_refused_terrain_body_leaves_no_terrain_and_touches_nothing_else() {
        let _hold = hold_jolt();
        let recording = include_str!("../../../fixtures/jolt-record/terrain-refusal.txt");
        let max_bodies: u32 = fixture_word(recording, "max_bodies")
            .parse()
            .expect("max bodies");
        let filled: usize = fixture_word(recording, "filled").parse().expect("filled");
        // The recording's shape: both attempts refuse, the terrain stays
        // missing, and the fill bodies stay live through both.
        assert_eq!(fixture_word(recording, "missing_first"), "true");
        assert_eq!(fixture_word(recording, "missing_swap"), "true");
        assert_eq!(
            fixture_word(recording, "filled"),
            fixture_word(recording, "live_swap")
        );
        let physics = crate::thread::Physics::for_frame(0.0909).expect("physics thread");
        let (first, second, state, recovery) = physics
            .on_thread(move || -> Result<_, NativeError> {
                let mut scene =
                    RegionScene::new(SceneSettings::new(GRAVITY_Z, max_bodies as i32)?)?;
                // The water the scene keeps, the swap recording's
                // `water_value`: the refusals must not touch it.
                scene.set_water_height(21.5)?;
                // Fill the table the way the oracle fills the backend's:
                // static boxes past the terrain slot, so the first
                // `set_height_map` meets the full table.
                let mut fill: Vec<(u32, *mut JPH_Shape)> = Vec::with_capacity(filled);
                {
                    let _guard = system_lock();
                    // SAFETY:
                    // Ownership: each box shape is cooked here with one owner
                    // ref and each body is created here with
                    // `CreateAndAddBody`; the body holds its own ref to its
                    // shape. This test removes each body and destroys each
                    // shape exactly once below, before the scene drops.
                    // Lifetime: the pointers live until that cleanup; the
                    // lock is held across the fill.
                    // Threading: the physics thread holds `system_lock`, so
                    // no step, create or destroy runs during the fill.
                    // Bounds: `filled` is the recording's count and the
                    // table's capacity; every position is a finite offset.
                    unsafe {
                        for index in 0..filled {
                            let (shape, _rotation) = cook_analytic(AnalyticKind::Box, [0.5; 3])?;
                            let id = add_static_body(
                                scene.bodies,
                                shape,
                                JPH_Vec3 {
                                    x: 10.0 + 2.0 * index as f32,
                                    y: 10.0,
                                    z: 10.0,
                                },
                                BOX_FRICTION,
                                BOX_RESTITUTION,
                                LAYER_STATIC,
                            )?;
                            fill.push((id, shape));
                        }
                    }
                }
                // The first create and the next attempt: both refused, as the
                // recording counts `failures_first` and `failures_swap`.
                let first = scene.set_height_map(&level_map(25.0));
                let second = scene.set_height_map(&level_map(22.0));
                // The scene the refusals left: no terrain body, no shape
                // pair, no handle, the retained water as the refusals found
                // it, and the refused map's padded field the second refusal
                // retained.
                let state = (
                    scene.terrain_body == INVALID_BODY,
                    scene.terrain_shape.is_null() && scene.terrain_inner.is_null(),
                    scene.handles.is_empty(),
                    scene.water_height(),
                    scene.terrain_field().len(),
                    scene.terrain_height_at(128.0, 128.0),
                );
                // Recovery: the fill leaves the table, and the swap the two
                // refusals could not place lands — the refused attempt's
                // destroyed pair left the scene and the allocator intact.
                {
                    let _guard = system_lock();
                    // SAFETY:
                    // Ownership: each id and shape came from the fill above
                    // and has not been removed; this is the one destroy of
                    // each. The body is removed before its shape, as `Drop`
                    // orders them.
                    // Lifetime: the pointers live until this block; the lock
                    // is held across it.
                    // Threading: the physics thread holds `system_lock`.
                    // Bounds: every id is one this system issued during the
                    // fill.
                    unsafe {
                        for (id, shape) in fill.drain(..) {
                            JPH_BodyInterface_RemoveAndDestroyBody(scene.bodies, id);
                            JPH_Shape_Destroy(shape);
                        }
                    }
                }
                scene.set_height_map(&level_map(22.0))?;
                let recovery = (
                    scene.water_height(),
                    scene.terrain_field().len(),
                    scene.terrain_height_at(128.0, 128.0),
                );
                Ok((first, second, state, recovery))
            })
            .expect("physics thread")
            .expect("scene");
        // Both attempts report the engine's refusal, one per attempt, as the
        // recording's `failures_first` and `failures_swap` count.
        assert_eq!(first, Err(NativeError::Body));
        assert_eq!(second, Err(NativeError::Body));
        // The refused scene: no terrain body, no shapes, no handle, and the
        // water untouched — while the refusals retained the refused map's
        // padded field, as Pin9 stores `_terrainField` after the swap attempt
        // either way (`JoltScene.cs` 3585-3595).
        let (body_invalid, shapes_null, handles_empty, water, field_len, height) = state;
        assert!(body_invalid, "the refused scene holds no terrain body");
        assert!(shapes_null, "the refused scene holds no shape pair");
        assert!(handles_empty, "a refused body records no handle");
        assert_eq!(water.to_bits(), 21.5f32.to_bits(), "the water stayed");
        assert_eq!(
            field_len,
            (REGION_METRES + 1) * (REGION_METRES + 1),
            "the refusals retained the refused map's padded square"
        );
        assert_eq!(
            height.to_bits(),
            22.0f32.to_bits(),
            "the retained field reads the refused map, not zero"
        );
        // The recovered scene: the swap the refusals could not place lands.
        let (water, field_len, height) = recovery;
        assert_eq!(
            water.to_bits(),
            21.5f32.to_bits(),
            "the recovery kept the water"
        );
        assert_eq!(
            field_len,
            (REGION_METRES + 1) * (REGION_METRES + 1),
            "the recovered field is the padded square"
        );
        assert_eq!(
            height.to_bits(),
            22.0f32.to_bits(),
            "the recovered height reads the new field"
        );
    }

    /// P3.8 (Q134): one explicit convex hull. A physical cut-box part of
    /// shape type CONVEX is the case `CookAsHull` true and `UseHullList`
    /// false (`JoltPrim.cs` 247–262) leaves: `CookMeshShapeCore`
    /// (`JoltScene.cs` 1546–1712) skips the hull list and the cells and
    /// `CreateConvexHullShape` (`JoltPhysicsBackend.cs` 1743–1756) cooks
    /// one hull of every mesher point at the scene's `MeshLod` 32. The body
    /// is dynamic, created inert and woken at the top of the next simulate,
    /// and its mass is the hull's `GetShapeVolume` times the SOP density
    /// scaled by 0.01 (`JoltPhysicsBackend.cs` 2192–2199). The recording
    /// (`ConvexOracle.cs`, `fixtures/jolt-record/convex.txt`) drops it 1 m
    /// onto the flat 25 m ground the way rest-ground does and reads the
    /// cook facts, the sleep heartbeat and pose, and the end pose that
    /// shows the rest holds. The close reads what Ferroan cooked back
    /// through the test-only `prim_cook` — the joltc shape subtype and the
    /// hull count, the mirror of `JoltPrim.ShapeKind` and `HullCount` — and
    /// compares them against the recorded `kind` and `hulls` lines, so a
    /// compound, a mesh or an analytic cook fails its own assert, not only
    /// a different volume. The cells of the default type, the triangle
    /// mesh, the bounding box and the analytic fast path all answer with
    /// different volume, mass or point bits than this recording holds.
    #[test]
    fn a_convex_hull_prim_holds_one_hull_and_rests_where_the_recording_says() {
        let _hold = hold_jolt();
        let heartbeat = (1.0 / HEARTBEAT_HZ) as f32;
        let recording = include_str!("../../../fixtures/jolt-record/convex.txt");
        let int = |key: &str| fixture_word(recording, key).parse::<i64>().expect(key);
        assert_eq!(fixture_word(recording, "scenario"), "convex");
        assert_eq!(fixture_word(recording, "rate_hz"), "11");
        assert_eq!(fixture_word(recording, "physics_rate_hz"), "0");
        assert_eq!(fixture_word(recording, "warmup"), "1");
        // The `kind` line is what the pin's part cooked: `ConvexOracle.cs`
        // reads `JoltPrim.ShapeKind` and `HullCount` off the live part and
        // throws on any difference, so it is a C#-measured fact. What
        // Ferroan cooked is measured below and compared against it and
        // against the other two criterion lines the oracle writes after its
        // throws guard them: the joltc subtype and the hull count, the
        // non-zero created mass, and the measured sleep time inside the
        // recorded deadline.
        assert_eq!(fixture_word(recording, "kind"), "hull(mesher)");
        assert_eq!(int("lod"), 32, "the scene's MeshLod");
        let volume = hex_f32(fixture_word(recording, "volume"));
        let mass = hex_f32(fixture_word(recording, "mass"));
        assert!(volume > 0.0 && mass > 0.0, "the hull has a volume");
        let beats = int("beats") as usize;
        let local = int("local") as u32;
        let position = fixture_bits(recording, "pos").map(f32::from_bits);
        let size = fixture_bits(recording, "size").map(f32::from_bits);
        let terrain = hex_f32(fixture_word(recording, "terrain"));
        assert_eq!(
            hex_f32(fixture_word(recording, "gravity_z")),
            GRAVITY_Z,
            "the shipped gravity"
        );
        let profile = crate::ProfilePrim {
            profile_begin: int("profile_begin") as u16,
            profile_end: int("profile_end") as u16,
            path_begin: int("path_begin") as u16,
            path_end: int("path_end") as u16,
            profile_curve: int("profile_curve") as u8,
            path_curve: int("path_curve") as u8,
            profile_hollow: int("hollow") as u16,
            path_scale_x: int("path_scale_x") as u8,
            path_scale_y: int("path_scale_y") as u8,
            path_shear_x: int("path_shear_x") as u8,
            path_shear_y: int("path_shear_y") as u8,
            path_twist: int("path_twist") as i8,
            path_twist_begin: int("path_twist_begin") as i8,
            path_taper_x: int("path_taper_x") as i8,
            path_taper_y: int("path_taper_y") as i8,
            path_skew: int("path_skew") as i8,
            path_radius_offset: int("path_radius_offset") as i8,
            path_revolutions: int("path_revolutions") as u8,
            size,
        };
        // The cut keeps the part off the analytic fast path, so the scene
        // cooks it the way `CookPrimShape` sends a mesher shape.
        let cuts = crate::PrimCuts {
            profile_begin: profile.profile_begin,
            profile_end: profile.profile_end,
            profile_hollow: profile.profile_hollow,
            path_twist: profile.path_twist,
            path_twist_begin: profile.path_twist_begin,
            path_begin: profile.path_begin,
            path_end: profile.path_end,
            path_taper_x: profile.path_taper_x,
            path_taper_y: profile.path_taper_y,
            path_scale_x: profile.path_scale_x,
            path_scale_y: profile.path_scale_y,
            path_shear_x: profile.path_shear_x,
            path_shear_y: profile.path_shear_y,
        };
        assert!(
            crate::analytic_shape(profile.profile_curve & 0x0F, profile.path_curve, cuts, size)
                .is_none(),
            "the cut part is not analytic"
        );
        // The hull is cooked from the ring vertices at the recorded lod:
        // the same point count the mesher gave the recording's cook.
        let rings = crate::prim_rings::straight_rings(&crate::prim_rings::StraightPrim {
            profile_begin: profile.profile_begin,
            profile_end: profile.profile_end,
            path_begin: profile.path_begin,
            path_end: profile.path_end,
            profile_curve: profile.profile_curve,
            path_curve: profile.path_curve,
            profile_hollow: profile.profile_hollow,
            path_scale_x: profile.path_scale_x,
            path_scale_y: profile.path_scale_y,
            path_shear_x: profile.path_shear_x,
            path_shear_y: profile.path_shear_y,
            path_twist: profile.path_twist,
            path_twist_begin: profile.path_twist_begin,
            size,
            lod: int("lod") as f32,
        })
        .expect("the straight-path rings");
        assert_eq!(
            rings.vertices.len(),
            int("points") as usize,
            "the hull's point count"
        );
        let density = hex_f32(fixture_word(recording, "density"));
        let gravity_modifier = hex_f32(fixture_word(recording, "gravity_modifier"));
        let buoyancy = hex_f32(fixture_word(recording, "buoyancy"));
        let friction = hex_f32(fixture_word(recording, "friction"));
        let restitution = hex_f32(fixture_word(recording, "restitution"));
        let mut rotation_words = fixture_word(recording, "rotation").split_whitespace();
        let rotation = std::array::from_fn(|_| {
            f32::from_bits(
                u32::from_str_radix(rotation_words.next().expect("a rotation word"), 16)
                    .expect("hex float"),
            )
        });
        let (cook, slept, last, awake) = run_scene(move |scene| {
            scene.set_height_map(&level_map(terrain))?;
            // The harness's one warm-up simulate before Setup.
            scene.update(heartbeat, 6)?;
            let placed = scene.sync_prims(
                &[],
                &[crate::ScenePrim {
                    local,
                    shape: crate::ScenePrimShape::Profile(profile),
                    position,
                    rotation,
                    sensor: false,
                    phantom: false,
                    physical: true,
                    convex: true,
                    dynamics: Some(crate::PrimDynamics {
                        density,
                        gravity_modifier,
                        buoyancy,
                    }),
                    link_root: local,
                    friction,
                    restitution,
                }],
            );
            assert_eq!(placed, 1);
            let cook = scene.prim_cook(local).expect("the placed convex prim");
            let mut slept = None;
            let mut last = None;
            let mut awake = 0;
            for beat in 0..beats {
                scene.activate_more();
                scene.update(heartbeat, 6).expect("step");
                let states = scene.read_prims().expect("read prims");
                assert_eq!(states.len(), 1);
                let (_local, state, active) = states[0];
                if active {
                    awake += 1;
                } else if slept.is_none() {
                    slept = Some((beat, state));
                }
                last = Some((state, active));
            }
            Ok((cook, slept, last, awake))
        });
        assert_eq!(cook.volume.to_bits(), volume.to_bits(), "the hull volume");
        assert_eq!(cook.mass.to_bits(), mass.to_bits(), "the body mass");
        assert!(cook.mass > 0.0, "the created mass is non-zero");
        assert_eq!(
            cook.sub_type,
            oxijolt_sys::JPH_ShapeSubType_ConvexHull,
            "the shape Ferroan cooked is the convex hull the kind line names"
        );
        assert_eq!(
            i64::from(cook.hulls),
            int("hulls"),
            "one hull, not a list or a compound"
        );
        let (sleep_beat, sleep_state) = slept.expect("the hull slept");
        assert_eq!(
            sleep_beat,
            fixture_word(recording, "sleep_sample")
                .parse::<usize>()
                .expect("the sleep sample"),
            "the sleep sample"
        );
        assert_eq!(
            sleep_beat + 1,
            int("sleep_index") as usize,
            "the sleep heartbeat"
        );
        assert_eq!(awake, sleep_beat, "every beat before the sleep was awake");
        assert_eq!(
            ((sleep_beat + 1) as f64 * (1.0 / 11.0)).to_bits(),
            u64::from_str_radix(fixture_word(recording, "sleep_t"), 16).expect("sleep_t"),
            "the sleep time"
        );
        // "At rest under the rest envelope": the measured sleep time sits
        // inside the recorded deadline (`deadline_s`, the run's end less the
        // margin), the fact the recording's `asleep_before_deadline` line
        // states and the oracle's throw guards.
        assert!(
            ((sleep_beat + 1) as f64 * (1.0 / 11.0))
                <= f64::from(hex_f32(fixture_word(recording, "deadline_s"))),
            "the hull slept inside the rest envelope"
        );
        assert_eq!(
            bits3(&sleep_state),
            (
                fixture_bits(recording, "sleep_pos"),
                fixture_bits(recording, "sleep_vel")
            ),
            "the sleep pose"
        );
        assert_eq!(
            [
                sleep_state.angular[0].to_bits(),
                sleep_state.angular[1].to_bits(),
                sleep_state.angular[2].to_bits()
            ],
            fixture_bits(recording, "sleep_ang"),
            "the sleep angular velocity"
        );
        let (end_state, end_active) = last.expect("the last sample");
        assert!(!end_active, "the hull was awake at the end of the run");
        assert_eq!(
            bits3(&end_state).0,
            fixture_bits(recording, "end_pos"),
            "the end pose"
        );
    }

    /// The hilltest rays (`JoltTestCommands.cs` 161-220) on the region scene.
    /// Each cooked `RayCast` with `QueryFilter.Terrain` hits at the recorded
    /// Z, including the cells where the closed form and the hit differ, and
    /// the hill's off-grid point. The slope and the hill are each installed
    /// on their own scene, since a scene holds one terrain. Under the settled
    /// slope box the ray is the recorded height, and the box bottom is the
    /// recorded gap above it.
    #[test]
    fn slope_and_hill_rays_match_the_recording() {
        let _hold = hold_jolt();
        let recording = include_str!("../../../fixtures/jolt-record/slope.txt");
        let hex = |word: &str| u32::from_str_radix(word, 16).expect("hex");
        let rays: Vec<(String, [u32; 4])> = recording
            .lines()
            .filter_map(|row| row.strip_prefix("ray "))
            .filter_map(|row| {
                let words: Vec<&str> = row.split_whitespace().collect();
                (words.len() == 5).then(|| {
                    (
                        words[0].to_owned(),
                        [hex(words[1]), hex(words[2]), hex(words[3]), hex(words[4])],
                    )
                })
            })
            .collect();
        assert_eq!(rays.len(), 9);
        let offgrid: Vec<u32> = fixture_word(recording, "offgrid")
            .split_whitespace()
            .take(4)
            .map(hex)
            .collect();
        let cast = |map: Vec<f32>, points: Vec<[f32; 2]>| {
            run_scene(move |scene| {
                scene.set_height_map(&map)?;
                let mut hits = Vec::with_capacity(points.len());
                for [x, y] in points {
                    let hit =
                        scene.ray_cast([x, y, 5000.0], [0.0, 0.0, -1.0], 10000.0, QUERY_TERRAIN)?;
                    hits.push(hit.map(|hit| hit.point[2].to_bits()));
                }
                Ok(hits)
            })
        };
        for (prefix, map) in [
            ("slope-", crate::terrain::tests_maps::slope()),
            ("hill-", crate::terrain::tests_maps::hill()),
        ] {
            let chosen: Vec<&(String, [u32; 4])> = rays
                .iter()
                .filter(|(name, _)| name.starts_with(prefix))
                .collect();
            let mut points: Vec<[f32; 2]> = chosen
                .iter()
                .map(|(_, bits)| [f32::from_bits(bits[0]), f32::from_bits(bits[1])])
                .collect();
            if prefix == "hill-" {
                points.push([f32::from_bits(offgrid[0]), f32::from_bits(offgrid[1])]);
            }
            let hits = cast(map, points.clone());
            for ((name, bits), hit) in chosen.iter().zip(&hits) {
                let [x, y] = [f32::from_bits(bits[0]), f32::from_bits(bits[1])];
                let formula = if prefix == "slope-" {
                    10.0 + x * 0.1
                } else {
                    crate::terrain::tests_maps::hill_at(x, y)
                };
                assert_eq!(formula.to_bits(), bits[2], "{name} formula");
                assert_eq!(*hit, Some(bits[3]), "{name} cooked ray");
            }
            if prefix == "hill-" {
                assert_eq!(
                    hits.last().copied().flatten(),
                    Some(offgrid[3]),
                    "off-grid ray"
                );
                assert_ne!(offgrid[2], offgrid[3], "the bilinear value is not the ray");
            }
        }
        let box_block = recording.split("\nbox\n").nth(1).expect("box block");
        let end = fixture_bits(box_block, "end_pos");
        let [x, y, z] = end.map(f32::from_bits);
        let hit = cast(crate::terrain::tests_maps::slope(), vec![[x, y]])[0];
        assert_eq!(
            hit,
            Some(hex(fixture_word(box_block, "ray"))),
            "ray under the box"
        );
        let cooked = f32::from_bits(hit.unwrap_or_default());
        assert_eq!(
            (z - 0.25 - cooked).to_bits(),
            hex(fixture_word(box_block, "bottom_gap")),
            "box bottom above the ray"
        );
        assert_eq!(
            (10.0 + x * 0.1_f32).to_bits(),
            hex(fixture_word(box_block, "formula")),
            "slope formula under the box"
        );
    }

    /// P3.2e (Q114): the retained field's `TerrainHeightAt` port
    /// (`JoltScene.cs` 195-210) reads the pinned C# bits over a non-flat
    /// field, not a rebuild: the hill at the recording's off-grid point gives
    /// the recorded bilinear `425B5799` and not the cooked ray `425B5780`
    /// (`slope.txt`'s `offgrid` line — the same recorded read
    /// `slope_and_hill_pad_as_recorded` compares for `GroundSpan`), the
    /// far-corner query clamps to `m - 1.001` and reads the recorded far
    /// sample `41C0A1BF` — the padded edge duplicates the last sample, so the
    /// cell's four neighbours are that sample — the corner query clamps to
    /// zero and reads the recorded `41BE5E7C`, and a non-finite coordinate
    /// reads zero: Ferroan's guard where the C# clamp lets NaN through into
    /// `(int)NaN` and an out-of-field index (the divergence noted in
    /// docs/found/Q114.md). A wrong neighbour index, a swapped axis, a missing
    /// clamp or a missing guard fails one of these.
    #[test]
    fn terrain_height_at_reads_the_recorded_hill_field() {
        let _hold = hold_jolt();
        let recording = include_str!("../../../fixtures/jolt-record/slope.txt");
        let offgrid: Vec<u32> = fixture_word(recording, "offgrid")
            .split_whitespace()
            .take(4)
            .map(|word| u32::from_str_radix(word, 16).expect("offgrid"))
            .collect();
        let hill_block = recording.split("\nhill\n").nth(1).expect("hill block");
        let sample = |prefix: &str| -> u32 {
            let row = hill_block
                .lines()
                .find(|row| row.starts_with(&format!("sample {prefix} ")))
                .unwrap_or_else(|| panic!("missing sample {prefix}"));
            u32::from_str_radix(row.split_whitespace().next_back().expect("bits"), 16)
                .expect("bits")
        };
        let corner = sample("0 0");
        let far = sample("255 255");
        let (x, y) = (f32::from_bits(offgrid[0]), f32::from_bits(offgrid[1]));
        let (height, clamped_high, clamped_low, nan, infinite) = run_scene(move |scene| {
            scene.set_height_map(&crate::terrain::tests_maps::hill())?;
            Ok((
                scene.terrain_height_at(x, y),
                scene.terrain_height_at(256.0, 256.0),
                scene.terrain_height_at(-1.0, -1.0),
                scene.terrain_height_at(f32::NAN, 128.0),
                scene.terrain_height_at(128.0, f32::INFINITY),
            ))
        });
        // The recorded off-grid read: the bilinear over the retained field,
        // which is not the cooked ray.
        assert_eq!(height.to_bits(), offgrid[2], "TerrainHeightAt on the hill");
        assert_ne!(height.to_bits(), offgrid[3], "the kept height is the ray");
        // The far corner clamps to `m - 1.001`: the cell's four samples are
        // the recorded far sample, the padded edge duplicating the last one.
        assert_eq!(clamped_high.to_bits(), far, "the far-corner query");
        // The corner clamps to zero: the first sample, at fx = fy = 0.
        assert_eq!(clamped_low.to_bits(), corner, "the corner query");
        // A non-finite coordinate reads zero; the guard keeps it out of the
        // field, where a clamp alone would not (an infinity clamps to the
        // far corner and reads that sample).
        assert_eq!(nan.to_bits(), 0.0f32.to_bits(), "a NaN coordinate");
        assert_eq!(
            infinite.to_bits(),
            0.0f32.to_bits(),
            "an infinite coordinate"
        );
    }

    /// Compares the three-box drop against `falling.txt`, the Pin9 record.
    fn check_falling(falling: &[Vec<(SceneBodyState, bool)>]) {
        let recording = include_str!("../../../fixtures/jolt-record/falling.txt");
        for row in recording.lines().filter(|row| row.starts_with("box ")) {
            let words: Vec<_> = row.split_whitespace().collect();
            let index = ["full", "half", "seam"]
                .iter()
                .position(|&name| name == words[1])
                .unwrap();
            let beat: usize = words[3].parse().unwrap();
            let field = |key| {
                let i = words.iter().position(|&w| w == key).unwrap();
                u32::from_str_radix(words[i + 1], 16).unwrap()
            };
            let state = &falling[beat][index].0;
            let position = ["px", "py", "pz"].map(field);
            let velocity = ["vx", "vy", "vz"].map(field);
            // Only the full- and half-gravity boxes have bounced by beat 45.
            // D150 pins the solver and MathF.Log rebound bits on Linux x64.
            if beat == 45 && words[1] != "seam" {
                for axis in 0..3 {
                    assert!(
                        (state.position[axis] - f32::from_bits(position[axis])).abs() <= 0.001,
                        "{row}: position {axis} was {}",
                        state.position[axis]
                    );
                    assert!(
                        (state.velocity[axis] - f32::from_bits(velocity[axis])).abs() <= 0.01,
                        "{row}: velocity {axis} was {}",
                        state.velocity[axis]
                    );
                }
                #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
                continue;
            }
            assert_eq!(bits3(state), (position, velocity), "{row}");
        }
    }

    /// The three boxes `falling.txt` drops onto a level 10 m map.
    fn add_falling_boxes(scene: &mut RegionScene) -> Result<(), NativeError> {
        scene.set_height_map(&level_map(10.0))?;
        for (x, factor) in [(40.0_f32, 1.0_f32), (96.0, 0.5), (160.0, 0.0)] {
            scene.add_wood_box([0.5, 0.5, 0.5], [x, 64.0, 40.0], true, factor)?;
        }
        Ok(())
    }

    /// joltc has one contact-procs table per process. A drop scene and a
    /// body-flags world stepped in turn on one thread each get their own
    /// sink: the drop still matches the Pin9 record bit for bit (its bounce
    /// is the law's), and the world still logs its pair.
    #[test]
    fn a_drop_and_a_flag_world_share_one_contact_table() {
        let _hold = hold_jolt();
        let heartbeat = (1.0 / HEARTBEAT_HZ) as f32;
        let physics = crate::thread::Physics::for_frame(0.0909).expect("physics thread");
        let (falling, contacts, slab, cube) = physics
            .on_thread(move || -> Result<_, NativeError> {
                // The world's listener exists before the scene's.
                let mut world = FlagWorld::open(16, GRAVITY_Z, &crate::JoltConfig::default())?;
                let slab = world.add_box(&BoxBody {
                    half: [4.0, 4.0, 0.5],
                    position: [0.0, 0.0, 0.0],
                    motion: 0,
                    layer: LAYER_STATIC,
                    sensor: false,
                    damping: 0.0,
                    velocity: [0.0; 3],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    angular: [0.0; 3],
                });
                let cube = world.add_box(&BoxBody {
                    half: [0.5; 3],
                    position: [0.0, 0.0, 2.0],
                    motion: 2,
                    layer: LAYER_DYNAMIC,
                    sensor: false,
                    damping: 0.0,
                    velocity: [0.0; 3],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    angular: [0.0; 3],
                });
                world.watch_contact(cube, true);
                world.activate(cube);
                let mut scene = RegionScene::new(SceneSettings::SHIPPED)?;
                add_falling_boxes(&mut scene)?;
                let mut samples = vec![scene.read_more()?];
                let mut contacts = Vec::new();
                for _ in 0..45 {
                    if !world.step(heartbeat, 6) {
                        return Err(NativeError::System);
                    }
                    contacts.extend(world.drain_contacts());
                    samples.extend(step_more(&mut scene, 1));
                }
                Ok((samples, contacts, slab, cube))
            })
            .expect("physics thread")
            .expect("both worlds");
        check_falling(&falling);
        assert_ne!(slab, INVALID_BODY);
        assert_ne!(cube, INVALID_BODY);
        let pair = |a: u32, b: u32| (a == slab && b == cube) || (a == cube && b == slab);
        assert!(
            contacts
                .iter()
                .any(|c| matches!(*c, ReportedContact::Begin { a, b } if pair(a, b)))
        );
        assert!(
            contacts
                .iter()
                .any(|c| matches!(*c, ReportedContact::Persist { a, b } if pair(a, b)))
        );
    }

    /// One report the `scene-contacts` recording holds.
    #[derive(Debug)]
    struct RecordedReport {
        persist: bool,
        a: u32,
        b: u32,
        point: [u32; 3],
        normal: [u32; 3],
        speed: u32,
        impulse: u32,
    }

    /// The block of one `case`, cut at the next case so its keys stay its own.
    fn case_block<'a>(recording: &'a str, case: &str) -> &'a str {
        let rest = recording
            .split(&format!("case {case}\n"))
            .nth(1)
            .unwrap_or_else(|| panic!("no case {case}"));
        match rest.find("\ncase ") {
            Some(at) => &rest[..at],
            None => rest,
        }
    }

    fn parse_report(case: &str, line: &str) -> RecordedReport {
        let mut phase: Option<&str> = None;
        let mut a: Option<u32> = None;
        let mut b: Option<u32> = None;
        let mut point = [None; 3];
        let mut normal = [None; 3];
        let mut speed: Option<u32> = None;
        let mut impulse: Option<u32> = None;
        for token in line.split_whitespace() {
            let (name, value) = token
                .split_once('=')
                .unwrap_or_else(|| panic!("{case}: {token}"));
            let bits =
                || u32::from_str_radix(value, 16).unwrap_or_else(|_| panic!("{case}: {token}"));
            match name {
                "i" => {
                    value
                        .parse::<usize>()
                        .unwrap_or_else(|_| panic!("{case}: {token}"));
                }
                "phase" => phase = Some(value),
                "a" => a = Some(bits()),
                "b" => b = Some(bits()),
                "px" => point[0] = Some(bits()),
                "py" => point[1] = Some(bits()),
                "pz" => point[2] = Some(bits()),
                "nx" => normal[0] = Some(bits()),
                "ny" => normal[1] = Some(bits()),
                "nz" => normal[2] = Some(bits()),
                "speed" => speed = Some(bits()),
                "impulse" => impulse = Some(bits()),
                other => panic!("{case}: unknown report field {other}"),
            }
        }
        let phase = phase.unwrap_or_else(|| panic!("{case}: no phase"));
        assert!(
            phase == "begin" || phase == "persist",
            "{case}: unknown phase {phase}"
        );
        RecordedReport {
            persist: phase == "persist",
            a: a.unwrap_or_else(|| panic!("{case}: no a")),
            b: b.unwrap_or_else(|| panic!("{case}: no b")),
            point: std::array::from_fn(|axis| {
                point[axis].unwrap_or_else(|| panic!("{case}: no point"))
            }),
            normal: std::array::from_fn(|axis| {
                normal[axis].unwrap_or_else(|| panic!("{case}: no normal"))
            }),
            speed: speed.unwrap_or_else(|| panic!("{case}: no speed")),
            impulse: impulse.unwrap_or_else(|| panic!("{case}: no impulse")),
        }
    }

    /// The recorded beats of one case: each beat's `(index, reports)`, in
    /// beat order, with the header's own count checked against the report
    /// lines that follow it.
    fn parse_contact_beats(
        block: &str,
        case: &str,
        beats: usize,
    ) -> Vec<(usize, Vec<RecordedReport>)> {
        let mut out: Vec<(usize, Vec<RecordedReport>)> = Vec::new();
        let mut index: Option<usize> = None;
        let mut count: Option<usize> = None;
        let mut reports: Vec<RecordedReport> = Vec::new();
        for line in block.lines() {
            if let Some(rest) = line.strip_prefix("beat ") {
                if let (Some(index), Some(count)) = (index, count) {
                    assert_eq!(
                        reports.len(),
                        count,
                        "{case} beat {index}: recorded {count} reports, held {}",
                        reports.len()
                    );
                    out.push((index, std::mem::take(&mut reports)));
                }
                let mut parts = rest.split_whitespace();
                let next: usize = parts
                    .next()
                    .unwrap_or_else(|| panic!("{case}: beat index"))
                    .parse()
                    .unwrap_or_else(|_| panic!("{case}: beat index"));
                assert_eq!(parts.next(), Some("n"), "{case}: beat header");
                count = Some(
                    parts
                        .next()
                        .unwrap_or_else(|| panic!("{case}: beat count"))
                        .parse()
                        .unwrap_or_else(|_| panic!("{case}: beat count")),
                );
                let expected = index.map_or(0, |previous| previous + 1);
                assert_eq!(next, expected, "{case}: beat order");
                index = Some(next);
            } else if let Some(rest) = line.strip_prefix("report ") {
                assert!(index.is_some(), "{case}: report before its beat");
                reports.push(parse_report(case, rest));
            }
        }
        if let (Some(index), Some(count)) = (index, count) {
            assert_eq!(
                reports.len(),
                count,
                "{case} beat {index}: recorded {count} reports, held {}",
                reports.len()
            );
            out.push((index, reports));
        }
        assert_eq!(out.len(), beats, "{case}: beat count");
        out
    }

    /// The backend contact reports `scene-contacts.txt` records (Q392): a
    /// watched drop, a quiet drop and a tilted spin onto one static platform,
    /// recorded on the pinned backend itself. The Rust scene builds the same
    /// bodies, wakes the box as the pending-activation drain does, and steps
    /// the same heartbeats. On linux-x64 every report field compares bit for
    /// bit (D150); elsewhere the run still proves the path: the reports that
    /// arrive are finite, and the first one is a Begin on the recorded pair,
    /// closing along the normal.
    #[test]
    fn scene_contacts_match_the_recording() {
        let _hold = hold_jolt();
        let recording = include_str!("../../../fixtures/jolt-record/scene-contacts.txt");
        assert_eq!(fixture_word(recording, "channel"), "backend");
        assert_eq!(
            fixture_word(recording, "baseline"),
            "det-886e0886-linux-x64"
        );
        let heartbeat = (1.0 / HEARTBEAT_HZ) as f32;
        assert_eq!(
            fixture_word(recording, "heartbeat"),
            format!("{:08X}", heartbeat.to_bits())
        );
        let collision_steps: i32 = fixture_word(recording, "collision_steps")
            .parse()
            .expect("collision steps");
        // The slice count the recording's backend stepped with: the oracle
        // drives the backend directly, one step per heartbeat, with the
        // config's own count (`ContactsOracle.cs` sets `CollisionSteps = 6`,
        // the shipped config's) — the scenario a `PhysicsStepRate = 0` region
        // runs, whose worker passes `collision_steps_at` the rate-0 branch's
        // configured count (`Engine::from_load`, thread.rs). The default
        // region's rate-45 worker computes a different count and the
        // recording does not reproduce it, so the tie is through the
        // production computation at rate 0: a change to the config's count
        // or to that branch fails here before any bit compares.
        let loaded = crate::jolt_config::load(
            &ferroan_config::Config::parse("[Startup]\nphysics = Jolt\n")
                .expect("the startup config parses"),
            heartbeat,
        );
        assert_eq!(
            collision_steps,
            collision_steps_at(
                0.0,
                loaded.config.collision_steps,
                loaded.config.physics_step_collision_steps
            ),
            "the fixture's slice count is not the rate-0 region's worker count"
        );
        // The solver inputs the recording names are the scene's own constants,
        // so a change on either side fails here before any bit compares.
        assert_eq!(
            fixture_word(recording, "gravity_z"),
            format!("{:08X}", GRAVITY_Z.to_bits())
        );
        assert_eq!(
            fixture_word(recording, "velocity_iterations"),
            VELOCITY_STEPS.to_string()
        );
        assert_eq!(
            fixture_word(recording, "position_iterations"),
            POSITION_STEPS.to_string()
        );
        assert_eq!(
            fixture_word(recording, "speculative_contact"),
            format!("{:08X}", SPECULATIVE_CONTACT_M.to_bits())
        );
        assert_eq!(
            fixture_word(recording, "sleep_velocity"),
            format!("{:08X}", SLEEP_VELOCITY.to_bits())
        );
        assert_eq!(
            fixture_word(recording, "min_velocity_for_restitution"),
            format!("{:08X}", MIN_VELOCITY_FOR_RESTITUTION.to_bits())
        );
        let from_bits = |words: [u32; 3]| {
            [
                f32::from_bits(words[0]),
                f32::from_bits(words[1]),
                f32::from_bits(words[2]),
            ]
        };
        let platform_half = from_bits(fixture_bits(recording, "platform_half"));
        let platform_pos = from_bits(fixture_bits(recording, "platform_pos"));
        for case in ["drop", "quiet", "tilted"] {
            let block = case_block(recording, case);
            let wants = fixture_word(block, "wants") == "1";
            let beats: usize = fixture_word(block, "beats").parse().expect("beats");
            let box_half = from_bits(fixture_bits(block, "box_half"));
            let box_pos = from_bits(fixture_bits(block, "box_pos"));
            let rotation_words = block
                .lines()
                .find_map(|line| line.strip_prefix("box_rot "))
                .unwrap_or_else(|| panic!("{case}: no box_rot"))
                .split_whitespace()
                .map(|word| {
                    u32::from_str_radix(word, 16)
                        .unwrap_or_else(|_| panic!("{case}: box_rot {word}"))
                });
            let rotation: Vec<u32> = rotation_words.collect();
            assert_eq!(rotation.len(), 4, "{case}: box_rot words");
            let box_rotation = [
                f32::from_bits(rotation[0]),
                f32::from_bits(rotation[1]),
                f32::from_bits(rotation[2]),
                f32::from_bits(rotation[3]),
            ];
            let box_linear = from_bits(fixture_bits(block, "box_lin"));
            let box_angular = from_bits(fixture_bits(block, "box_ang"));
            // The parser's own asserts (beat order, beat count, report
            // counts against the headers) run on every host; only linux-x64
            // binds the reports for the bit compare, so the binding is
            // gated with the loop that reads it and the other hosts run the
            // call unbound instead of carrying an unused variable.
            #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
            let recorded = parse_contact_beats(block, case, beats);
            #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
            let _ = parse_contact_beats(block, case, beats);
            let got = run_scene(move |scene| {
                scene.add_scenario_box(
                    platform_half,
                    platform_pos,
                    [0.0, 0.0, 0.0, 1.0],
                    false,
                    1.0,
                    [0.0; 3],
                    [0.0; 3],
                    false,
                )?;
                scene.add_scenario_box(
                    box_half,
                    box_pos,
                    box_rotation,
                    true,
                    1.0,
                    box_linear,
                    box_angular,
                    wants,
                )?;
                // The pending-activation drain at the top of the first
                // Simulate: the box wakes before the first step.
                scene.activate_more();
                let mut out = Vec::with_capacity(beats);
                for _ in 0..beats {
                    scene.update(heartbeat, collision_steps)?;
                    out.push(scene.drain_contacts());
                }
                Ok(out)
            });
            assert_eq!(got.len(), beats, "{case}: heartbeat count");
            #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
            for (beat, ((_index, want), got_reports)) in recorded.iter().zip(got.iter()).enumerate()
            {
                assert_eq!(
                    got_reports.len(),
                    want.len(),
                    "{case} beat {beat}: report count\nexpected {want:?}\ngot {got_reports:?}"
                );
                for (index, (report, got_report)) in want.iter().zip(got_reports).enumerate() {
                    assert_eq!(
                        got_report.phase,
                        if report.persist {
                            SceneContactPhase::Persist
                        } else {
                            SceneContactPhase::Begin
                        },
                        "{case} beat {beat} report {index}: phase"
                    );
                    assert_eq!(
                        got_report.a, report.a,
                        "{case} beat {beat} report {index}: a"
                    );
                    assert_eq!(
                        got_report.b, report.b,
                        "{case} beat {beat} report {index}: b"
                    );
                    for axis in 0..3 {
                        assert_eq!(
                            got_report.point[axis].to_bits(),
                            report.point[axis],
                            "{case} beat {beat} report {index}: point {axis}"
                        );
                        assert_eq!(
                            got_report.normal[axis].to_bits(),
                            report.normal[axis],
                            "{case} beat {beat} report {index}: normal {axis}"
                        );
                    }
                    assert_eq!(
                        got_report.relative_speed.to_bits(),
                        report.speed,
                        "{case} beat {beat} report {index}: relative speed"
                    );
                    assert_eq!(
                        got_report.impulse.to_bits(),
                        report.impulse,
                        "{case} beat {beat} report {index}: impulse"
                    );
                }
            }
            #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
            {
                // D150 pins the report bits to Linux x64; the solver's contact
                // law carries the platform logarithm past the first touch. The
                // path itself still has to hold everywhere.
                let first = got
                    .iter()
                    .flatten()
                    .next()
                    .unwrap_or_else(|| panic!("{case}: no report arrived"));
                assert_eq!(first.phase, SceneContactPhase::Begin, "{case}: first phase");
                let pair = [first.a, first.b];
                assert!(
                    pair.contains(&0x0100_0000) && pair.contains(&0x0100_0001),
                    "{case}: first pair was {pair:?}"
                );
                for report in got.iter().flatten() {
                    assert!(
                        report
                            .point
                            .iter()
                            .chain(&report.normal)
                            .all(|v| v.is_finite())
                            && report.relative_speed.is_finite()
                            && report.impulse.is_finite(),
                        "{case}: a report carried a non-finite field"
                    );
                }
                assert!(
                    first.relative_speed < 0.0,
                    "{case}: the first contact did not close ({})",
                    first.relative_speed
                );
            }
        }
    }

    /// The quiet case proves the two gates on the same drop the watched case
    /// steps: with no watcher every Begin carries no estimate and the Persist
    /// gate forwards nothing, while the watched drop estimates and persists.
    /// The two recordings share the geometry, so the simulation bits are the
    /// same and only the reports differ.
    #[test]
    fn the_quiet_and_watched_drops_differ_only_in_the_gates() {
        let _hold = hold_jolt();
        let recording = include_str!("../../../fixtures/jolt-record/scene-contacts.txt");
        let drop = case_block(recording, "drop");
        let quiet = case_block(recording, "quiet");
        assert_eq!(fixture_word(drop, "wants"), "1");
        assert_eq!(fixture_word(quiet, "wants"), "0");
        for key in [
            "box_half", "box_pos", "box_rot", "box_lin", "box_ang", "beats",
        ] {
            assert_eq!(fixture_word(drop, key), fixture_word(quiet, key), "{key}");
        }
        // Field-exact: every report line parses through the same reader the
        // bit comparison uses, so no check here is a substring of a line.
        let drop_reports: Vec<RecordedReport> = drop
            .lines()
            .filter_map(|line| line.strip_prefix("report "))
            .map(|line| parse_report("drop", line))
            .collect();
        let quiet_reports: Vec<RecordedReport> = quiet
            .lines()
            .filter_map(|line| line.strip_prefix("report "))
            .map(|line| parse_report("quiet", line))
            .collect();
        assert!(
            !drop_reports.is_empty() && !quiet_reports.is_empty(),
            "a case recorded no reports at all"
        );
        assert!(
            drop_reports.iter().any(|report| report.persist),
            "the watched drop recorded no Persist"
        );
        assert!(
            !quiet_reports.iter().any(|report| report.persist),
            "the quiet drop forwarded a Persist"
        );
        // Field-exact and in beat order: the two cases share every geometry
        // key, so the simulation bits are the same and only the reports
        // differ — every quiet Begin is the watched drop's Begin field for
        // field, impulse aside. This is what proves the wants flag touches
        // the report path only.
        let drop_begins: Vec<&RecordedReport> = drop_reports
            .iter()
            .filter(|report| !report.persist)
            .collect();
        assert_eq!(
            drop_begins.len(),
            quiet_reports.len(),
            "the Begin counts differ"
        );
        for (index, (want, got)) in drop_begins.iter().zip(&quiet_reports).enumerate() {
            assert_eq!(got.a, want.a, "quiet Begin {index}: pair a");
            assert_eq!(got.b, want.b, "quiet Begin {index}: pair b");
            assert_eq!(got.point, want.point, "quiet Begin {index}: point");
            assert_eq!(got.normal, want.normal, "quiet Begin {index}: normal");
            assert_eq!(got.speed, want.speed, "quiet Begin {index}: relative speed");
        }
        let zero = 0.0f32.to_bits();
        assert!(
            quiet_reports.iter().all(|report| report.impulse == zero),
            "the quiet drop estimated an impulse"
        );
        assert!(
            drop_reports.iter().any(|report| report.impulse != zero),
            "the watched drop estimated no impulse at the impact"
        );
    }

    /// The frame path delivers reports: the worker's heartbeat steps the
    /// region scene and `scene_contacts` drains what the callbacks built. A
    /// wood box over the level map, created without a watcher: every report
    /// is a Begin with no estimate, and the gate forwards no Persist.
    #[test]
    fn the_worker_path_delivers_contact_reports() {
        let _hold = hold_jolt();
        let dt = (1.0 / HEARTBEAT_HZ) as f32;
        let config = ferroan_config::Config::parse("[Jolt]\nPhysicsStepRate = 0").unwrap();
        let physics = crate::Physics::start(&config, dt).expect("physics");
        physics.set_scene_terrain(&level_map(25.0)).unwrap();
        physics
            .add_scene_box([0.5; 3], [128.0, 128.0, 30.5], true, 1.0)
            .unwrap();
        let mut begins = 0usize;
        let mut persists = 0usize;
        let mut first: Option<SceneContactReport> = None;
        for _ in 0..30 {
            physics.heartbeat(f64::from(dt)).unwrap();
            for report in physics.scene_contacts().unwrap() {
                assert_eq!(
                    report.impulse.to_bits(),
                    0.0f32.to_bits(),
                    "an unwatched box estimated an impulse"
                );
                match report.phase {
                    SceneContactPhase::Begin => begins += 1,
                    SceneContactPhase::Persist => persists += 1,
                }
                if first.is_none() {
                    first = Some(report);
                }
            }
        }
        let first = first.expect("the drop reported no contact");
        assert!(begins >= 1, "the drop reported no Begin");
        assert_eq!(
            persists, 0,
            "the gate forwarded a Persist without a watcher"
        );
        let pair = [first.a, first.b];
        assert!(
            pair.contains(&0x0100_0000) && pair.contains(&0x0100_0001),
            "the first pair was {pair:?}"
        );
        assert!(
            first.relative_speed < 0.0,
            "the first contact did not close"
        );
    }

    /// The report ring counts what the cap drops, as the backend ring does:
    /// the held reports stop at `MaxContactConstraints * 2` and every report
    /// past the cap increments the drop count instead.
    #[test]
    fn the_report_ring_counts_what_the_cap_drops() {
        let law = ContactLaw::new(std::ptr::null_mut(), GRAVITY_Z, 0.02, 0.36);
        let report = |index: u32| StoredReport {
            a: 1,
            b: index,
            phase: PHASE_BEGIN,
            point: [0.0; 3],
            normal: [0.0, 0.0, 1.0],
            relative_speed: 0.0,
            impulse: 0.0,
        };
        for index in 0..CONTACT_RING_CAP as u32 {
            law.push_report(report(index));
        }
        law.push_report(report(u32::MAX - 1));
        law.push_report(report(u32::MAX - 2));
        let (reports, dropped) = law.drain_reports();
        assert_eq!(reports.len(), CONTACT_RING_CAP);
        assert_eq!(dropped, 2);
        assert_eq!(reports[0].b, 0);
        assert_eq!(reports[CONTACT_RING_CAP - 1].b, CONTACT_RING_CAP as u32 - 1);
        let (again, dropped) = law.drain_reports();
        assert!(again.is_empty());
        assert_eq!(dropped, 0);
    }

    /// The drain is where the ring's cap becomes a `physics.contacts`
    /// report: seed the scene's law past the cap through the same push the
    /// callbacks make, drain through the production path, and the held
    /// reports stop at the cap, the unheld bodies read handle 0, and the one
    /// drop hit lands on the counter. The count is exact under the crate's
    /// shared limit lock: the collision admission and FlagWorld tests report
    /// the same id and hold the same lock, so none can race this delta.
    #[test]
    fn the_scene_drain_reports_what_the_ring_cap_drops() {
        let _hold = hold_jolt();
        let _limits = crate::terrain::test_refusal_lock();
        let before = contact_drops();
        let reports = run_scene(|scene| {
            let law = scene
                .sink
                .law()
                .expect("the region scene's sink is the law");
            for index in 0..=CONTACT_RING_CAP as u32 + 1 {
                law.push_report(StoredReport {
                    a: 1,
                    b: index,
                    phase: PHASE_BEGIN,
                    point: [0.0; 3],
                    normal: [0.0, 0.0, 1.0],
                    relative_speed: 0.0,
                    impulse: 0.0,
                });
            }
            Ok(scene.drain_contacts())
        });
        assert_eq!(
            reports.len(),
            CONTACT_RING_CAP,
            "the drain held reports past the cap"
        );
        assert!(
            reports.iter().all(|report| report.a == 0 && report.b == 0),
            "a body the scene does not hold did not read handle 0"
        );
        assert_eq!(
            contact_drops(),
            before + 1,
            "the drain did not report the ring's drops exactly once"
        );
    }

    /// The wants record's lifecycle on both ends C# keeps: `AddBody`
    /// creates the record with the descriptor's flag and `RemoveBody`
    /// removes it (`JoltPhysicsBackend.cs` 2157, 2168 and 2241, Pin9), so
    /// an id Jolt recycles never inherits a stale flag — the stale-identity
    /// failure the cached-pose review taught. The weld sync and the
    /// compound rebuild retire ids the same way, and the recreated root's
    /// record is carried again, false until the subscription row flips it
    /// through the setter (2963), as C#'s module recomputes it across a
    /// recreate (`JoltPrim.cs` 576).
    #[test]
    fn the_wants_record_lives_and_dies_with_its_body() {
        let _hold = hold_jolt();
        run_scene(|scene| {
            let keys = |scene: &RegionScene| {
                scene
                    .sink
                    .law()
                    .expect("the scene has a law")
                    .wants
                    .read()
                    .unwrap_or_else(PoisonError::into_inner)
                    .keys()
                    .copied()
                    .collect::<Vec<u32>>()
            };
            let prim = |local: u32, link: u32| ScenePrim {
                local,
                shape: crate::ScenePrimShape::Analytic(crate::AnalyticShape::Box {
                    half: [0.5; 3],
                }),
                position: [64.5, 64.5, 40.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
                sensor: false,
                phantom: false,
                physical: true,
                convex: false,
                dynamics: Some(crate::PrimDynamics {
                    density: 1000.0,
                    gravity_modifier: 0.0,
                    buoyancy: 0.0,
                }),
                link_root: link,
                friction: 0.6,
                restitution: 0.5,
            };
            // The terrain and the box creator carry their records too.
            scene.set_height_map(&level_map(25.0))?;
            let terrain = scene.terrain_body;
            scene.add_wood_box([0.5; 3], [64.5, 64.5, 30.0], true, 1.0)?;
            let wood = scene.more_bodies[0].id;
            let mut held = vec![terrain, wood];
            held.sort_unstable();
            assert_eq!(keys(scene), held, "terrain and the wood box hold records");
            // A placed prim carries its record, false: the subscription
            // count that fills the value in C# is a later row.
            assert_eq!(scene.sync_prims(&[], &[prim(7301, 7301)]), 1);
            let root1 = scene.prims[&7301].id;
            let mut held = vec![terrain, wood, root1];
            held.sort_unstable();
            assert_eq!(keys(scene), held, "the placed prim holds a record");
            assert!(
                !scene.sink.law().expect("law").wants(root1),
                "an unsubscribed prim carries false"
            );
            // The setter flips it — what the subscription row calls (2963).
            scene.sink.law().expect("law").set_wants(root1, true);
            assert!(
                scene.sink.law().expect("law").wants(root1),
                "the setter flips the record"
            );
            // A physical child joins the root's pending weld list: `link`
            // records the membership and marks the root, and the rebuild
            // waits for the drain (`JoltPrim.cs` 2022–2042,
            // `JoltScene.cs` 2768–2783, Q142), so the sync leaves both
            // bodies as they are. The drain's weld destroys the child's
            // body and the rebuild replaces the root's. Both retired ids
            // leave the table (2241); the new root's record is carried,
            // false.
            assert_eq!(scene.sync_prims(&[], &[prim(7302, 7301)]), 1);
            assert_eq!(scene.prims[&7301].id, root1, "the weld waits for the drain");
            scene.drain_dirty_links();
            let root2 = scene.prims[&7301].id;
            assert_ne!(root2, root1, "the rebuild replaced the root's body");
            let mut held = vec![terrain, wood, root2];
            held.sort_unstable();
            assert_eq!(keys(scene), held, "both retired ids left the table");
            assert!(
                !scene.sink.law().expect("law").wants(root2),
                "the recreation carries false"
            );
            // Removing the root kills its record with the body (2241).
            scene.sync_prims(&[7301], &[]);
            let mut held = vec![terrain, wood];
            held.sort_unstable();
            assert_eq!(keys(scene), held, "the record died with the body");
            Ok(())
        })
    }

    /// The enabled cells of Pin9 `JoltPhysicsBackend.ShouldCollide`
    /// (lines 790-846), before the query, parked, phantom and moving-static
    /// rewrites, as `(Terrain, Static, Dynamic, Avatar, Sensor, Debris)` pairs.
    #[test]
    fn layer_table_matches_pin9_should_collide() {
        const ENABLED: [(u32, u32); 14] = [
            (0, 2),
            (0, 3),
            (0, 5),
            (1, 2),
            (1, 3),
            (1, 4),
            (1, 5),
            (2, 2),
            (2, 3),
            (2, 4),
            (2, 5),
            (3, 3),
            (3, 4),
            (3, 5),
        ];
        let base = |a: u32, b: u32| ENABLED.contains(&(a.min(b), a.max(b)));
        for a in 0..REGION_LAYERS {
            for b in 0..REGION_LAYERS {
                let want = if a == 6 || b == 6 || a == 9 || b == 9 {
                    false
                } else if a == 7 || b == 7 {
                    a == 0 || b == 0
                } else {
                    let fold = |l: u32| if l == 8 { 1 } else { l };
                    base(fold(a), fold(b))
                };
                assert_eq!(should_collide(a, b), want, "layers {a} and {b}");
            }
            let bucket = match a {
                0 | 1 => 0,
                4 => 2,
                _ => 1,
            };
            assert_eq!(broad_phase(a), bucket, "layer {a}");
        }
        assert_eq!(convex_radius([0.5, 0.5, 0.5]), 0.05);
        assert_eq!(
            convex_radius([0.1, 2.0, 2.0]).to_bits(),
            (0.1_f32 * 0.1).to_bits()
        );
        assert_eq!(convex_radius([-1.0, 1.0, 1.0]), 0.0);
        assert_eq!(convex_radius([f32::INFINITY; 3]), 0.05);
        assert_eq!(convex_radius([f32::NAN, 1.0, 1.0]), 0.0);
    }

    fn fixture_word<'a>(text: &'a str, key: &str) -> &'a str {
        text.lines()
            .find_map(|line| {
                line.split_once(' ')
                    .filter(|(name, _)| *name == key)
                    .map(|(_, v)| v)
            })
            .unwrap()
    }

    fn fixture_bits(text: &str, key: &str) -> [u32; 3] {
        let mut words = fixture_word(text, key).split_whitespace();
        std::array::from_fn(|_| u32::from_str_radix(words.next().unwrap(), 16).unwrap())
    }

    fn compare_sleep(samples: &[Vec<(SceneBodyState, bool)>], recording: &str) {
        let first = samples
            .iter()
            .position(|pair| !pair[0].1)
            .expect("first sleep");
        assert_eq!(
            first,
            fixture_word(recording, "sleep_sample")
                .parse::<usize>()
                .unwrap()
        );
        assert_eq!(
            bits3(&samples[first][0].0),
            (
                fixture_bits(recording, "sleep_pos"),
                fixture_bits(recording, "sleep_vel")
            )
        );
    }

    fn hex_f32(text: &str) -> f32 {
        f32::from_bits(u32::from_str_radix(text, 16).expect("hex float"))
    }

    fn assert_hit(hit: &SceneRayHit, point: [u32; 3], normal: [u32; 3], distance: u32, user: u64) {
        let got = (
            hit.point[0].to_bits(),
            hit.point[1].to_bits(),
            hit.point[2].to_bits(),
            hit.normal[0].to_bits(),
            hit.normal[1].to_bits(),
            hit.normal[2].to_bits(),
            hit.distance.to_bits(),
            hit.user_data,
        );
        let want = (
            point[0], point[1], point[2], normal[0], normal[1], normal[2], distance, user,
        );
        assert_eq!(got, want, "ray {}", fmt_hit(hit));
    }

    #[test]
    fn worker_rays_match_native_body_handles_and_short_spans() {
        let _hold = hold_jolt();
        let recording = include_str!("../../../fixtures/jolt-record/scene-rays.txt");
        let displacement = ray_direction([0.0; 3], [1.0, 2.0, 3.0], 10.0).unwrap();
        assert_eq!(
            [displacement.x, displacement.y, displacement.z].map(f32::to_bits),
            fixture_bits(recording, "oblique")
        );
        let physics = crate::Physics::for_frame(1.0 / 11.0).unwrap();
        physics.set_scene_terrain(&level_map(25.0)).unwrap();
        for (z, local) in [(40.0, 7101), (36.0, 7102)] {
            physics
                .add_scene_static(AnalyticKind::Box, [1.0; 3], [64.5, 64.5, z], local)
                .unwrap();
        }
        let origin = [64.5, 64.5, 50.0];
        let direction = [0.0, 0.0, -1.0];
        let filter = QUERY_TERRAIN | QUERY_STATIC;
        let closest = physics
            .scene_ray(origin, direction, 30.0, filter)
            .unwrap()
            .unwrap();
        let describe = |h: &SceneRayHit| {
            format!(
                "hit {} {} {:08X} {:08X} {:08X}",
                h.body,
                h.user_data,
                h.distance.to_bits(),
                h.point[2].to_bits(),
                h.normal[2].to_bits()
            )
        };
        let mut lines = recording.lines().skip(2);
        while let Some(span) = lines.next() {
            let mut fields = span.split_whitespace();
            assert_eq!(fields.next(), Some("span"));
            let limit = fields.next().unwrap().parse().unwrap();
            let count: usize = fields.next().unwrap().parse().unwrap();
            let hits = physics
                .scene_rays(origin, direction, 30.0, filter, limit)
                .unwrap();
            assert_eq!(hits.len(), count);
            assert_eq!(describe(&closest), describe(&hits[0]));
            for hit in hits {
                assert_eq!(Some(describe(&hit).as_str()), lines.next());
            }
        }
        assert!(
            physics
                .scene_rays(origin, direction, 30.0, filter, 0)
                .unwrap()
                .is_empty()
        );
        assert!(matches!(
            physics.scene_rays(origin, direction, 30.0, filter, RAY_COLLECT_CAP + 1),
            Err(NativeError::Bounds)
        ));
    }

    /// Pin9's cast channel against the P3.7a cut box
    /// (`fixtures/jolt-record/cut-ray.txt`): the part `CookPrimShape` refuses
    /// to build analytically, mesher-cooked into a static triangle mesh and
    /// cast through `JoltScene.RaycastWorld` (`JoltScene.cs` 2274–2280). The
    /// recording names a hit through the cut, a hit on the face beside the
    /// opening, and a miss along the extrusion axis through the void the cut
    /// leaves. Every number is compared bit for bit, and the analytic fast
    /// path is asserted to refuse the same parameters, so the mesh cook is the
    /// only thing that can answer.
    ///
    /// `CastAll` (2415–2448) normalises the direction, clips the ray to the
    /// region and reports `Depth = from + Distance`. Each recorded ray is
    /// already unit and both of its ends are inside the clip box, so the
    /// normalise changes nothing and the clip leaves `from` at 0; a divergence
    /// in either would show as differing bits below.
    #[test]
    fn a_ray_through_the_cut_hits_and_the_opening_misses_as_recorded() {
        let _hold = hold_jolt();
        let recording = include_str!("../../../fixtures/jolt-record/cut-ray.txt");
        fn bits(word: &str) -> f32 {
            f32::from_bits(hex(word))
        }
        fn hex(word: &str) -> u32 {
            u32::from_str_radix(word, 16).expect("bits")
        }
        fn words(text: &str) -> Vec<&str> {
            text.split_whitespace().collect()
        }
        fn line<'a>(recording: &'a str, prefix: &str) -> &'a str {
            recording
                .lines()
                .find(|text| text.starts_with(prefix))
                .unwrap_or_else(|| panic!("the recording has no {prefix} line"))
        }
        fn field<'a>(shape: &'a [&str], name: &str) -> &'a str {
            shape
                .iter()
                .position(|word| *word == name)
                .and_then(|at| shape.get(at + 1))
                .copied()
                .unwrap_or_else(|| panic!("the shape line has no {name}"))
        }
        fn triple(shape: &[&str], name: &str) -> [f32; 3] {
            let at = shape
                .iter()
                .position(|word| *word == name)
                .unwrap_or_else(|| panic!("the shape line has no {name}"));
            std::array::from_fn(|i| bits(shape[at + 1 + i]))
        }
        assert_eq!(words(line(recording, "scenario "))[1], "cut-ray");

        let shape = words(line(recording, "shape "));
        let size = triple(&shape, "size");
        let profile = crate::ProfilePrim {
            profile_begin: field(&shape, "profile_begin")
                .parse()
                .expect("profile begin"),
            profile_end: field(&shape, "profile_end").parse().expect("profile end"),
            path_begin: field(&shape, "path_begin").parse().expect("path begin"),
            path_end: field(&shape, "path_end").parse().expect("path end"),
            profile_curve: field(&shape, "profile").parse().expect("profile"),
            path_curve: field(&shape, "path").parse().expect("path"),
            profile_hollow: field(&shape, "hollow").parse().expect("hollow"),
            path_scale_x: 100,
            path_scale_y: 100,
            path_shear_x: 0,
            path_shear_y: 0,
            path_twist: 0,
            path_twist_begin: 0,
            path_taper_x: 0,
            path_taper_y: 0,
            path_skew: 0,
            path_radius_offset: 0,
            path_revolutions: 0,
            size,
        };
        // The P3.7a parameters, and the fast path `PrimHasNoCuts` gate keeps:
        // a profile begin past zero is a cut, so nothing analytic answers.
        assert_eq!(profile.profile_begin, 9375, "the P3.7a cut box");
        assert!(
            crate::analytic_shape(
                profile.profile_curve & 0x0F,
                profile.path_curve,
                crate::PrimCuts {
                    profile_begin: profile.profile_begin,
                    profile_end: profile.profile_end,
                    profile_hollow: profile.profile_hollow,
                    path_twist: 0,
                    path_twist_begin: 0,
                    path_begin: profile.path_begin,
                    path_end: profile.path_end,
                    path_taper_x: 0,
                    path_taper_y: 0,
                    path_scale_x: 100,
                    path_scale_y: 100,
                    path_shear_x: 0,
                    path_shear_y: 0,
                },
                size
            )
            .is_none(),
            "the analytic fast path answered a cut profile"
        );

        let physics = crate::Physics::for_frame(1.0 / 11.0).expect("thread");
        physics
            .set_scene_terrain(&level_map(bits(words(line(recording, "terrain "))[1])))
            .expect("terrain");
        let local: u32 = field(&shape, "local").parse().expect("local");
        assert_eq!(
            physics
                .sync_scene_prims(
                    Vec::new(),
                    vec![crate::ScenePrim {
                        local,
                        shape: crate::ScenePrimShape::Profile(profile),
                        position: triple(&shape, "pos"),
                        rotation: [0.0, 0.0, 0.0, 1.0],
                        sensor: false,
                        phantom: false,
                        physical: false,
                        convex: false,
                        // The harness's `AddPart` gives a physical part density
                        // 1000; this one is static and carries none.
                        dynamics: None,
                        link_root: local,
                        friction: 0.6,
                        restitution: 0.5,
                    }]
                )
                .expect("sync"),
            1
        );
        physics.heartbeat(1.0 / 11.0).expect("heartbeat");

        let rays: Vec<&str> = recording
            .lines()
            .filter(|text| text.starts_with("ray "))
            .collect();
        let replies: Vec<&str> = recording
            .lines()
            .filter(|text| text.starts_with("reply "))
            .collect();
        assert_eq!(rays.len(), replies.len(), "every ray has a reply");
        assert_eq!(rays.len(), 3, "the recording cast three rays");
        let mut hit_count = 0;
        let mut miss_count = 0;
        for (ray, reply) in rays.iter().zip(&replies) {
            let ray = words(ray);
            let reply = words(reply);
            assert_eq!(ray[1], reply[1], "the reply order");
            let name = ray[1];
            let origin = std::array::from_fn(|i| bits(ray[3 + i]));
            let direction = std::array::from_fn(|i| bits(ray[7 + i]));
            let length = bits(ray[11]);
            assert_eq!(
                direction.iter().map(|v| v * v).sum::<f32>(),
                1.0,
                "{name} is not unit, so CastAll's normalise would move it"
            );
            for axis in 0..3 {
                let end = origin[axis] + direction[axis] * length;
                let (low, high) = if axis == 2 {
                    (-128.0, 10_000.0)
                } else {
                    (-8.0, REGION_METRES as f32 + 8.0)
                };
                assert!(
                    (low..=high).contains(&origin[axis]) && (low..=high).contains(&end),
                    "{name} leaves the clip box on axis {axis}"
                );
            }
            let hit = physics
                .scene_ray(origin, direction, length, QUERY_DEFAULT)
                .expect("cast");
            match reply[3] {
                "0" => {
                    assert_eq!(reply.len(), 4, "{name} recorded a miss with numbers");
                    assert!(hit.is_none(), "{name} recorded a miss and Rust hit");
                    miss_count += 1;
                }
                "1" => {
                    assert_eq!(reply.len(), 16, "{name} reply is not one hit");
                    let hit =
                        hit.unwrap_or_else(|| panic!("{name} recorded a hit and Rust missed"));
                    // `ConsumerID`: the struck child of a welded linkset, else
                    // the body's part (`JoltScene.cs` 2440–2445).
                    let consumer = if hit.child_user_data != 0 {
                        hit.child_user_data
                    } else {
                        u32::try_from(hit.user_data).unwrap_or(0)
                    };
                    assert_eq!(
                        consumer,
                        reply[5].parse::<u32>().expect("consumer"),
                        "{name} consumer"
                    );
                    assert_eq!(
                        hit.point.map(f32::to_bits),
                        std::array::from_fn(
                            |i| u32::from_str_radix(reply[7 + i], 16).expect("bits")
                        ),
                        "{name} position"
                    );
                    assert_eq!(
                        hit.normal.map(f32::to_bits),
                        std::array::from_fn(
                            |i| u32::from_str_radix(reply[11 + i], 16).expect("bits")
                        ),
                        "{name} normal"
                    );
                    assert_eq!(
                        hit.distance.to_bits(),
                        u32::from_str_radix(reply[15], 16).expect("bits"),
                        "{name} depth"
                    );
                    hit_count += 1;
                }
                other => panic!("{name} recorded {other} hits; the cast asked for one"),
            }
        }
        assert_eq!(
            (hit_count, miss_count),
            (2, 1),
            "the recording does not name a hit through the cut and a miss through the opening"
        );
    }

    #[test]
    fn coincident_raw_hits_do_not_fill_the_output_span() {
        let first = JPH_RayCastResult {
            bodyID: 1,
            fraction: 0.1,
            subShapeID2: 0,
        };
        let mut bucket = RayBucket {
            origin: [0.0; 3],
            direction: [0.0, 0.0, -10.0],
            limit: 2,
            previous: None,
            hits: [first; RAY_COLLECT_CAP],
            count: 0,
        };
        for _ in 0..=RAY_COLLECT_CAP {
            bucket.keep(first);
        }
        bucket.keep(JPH_RayCastResult { bodyID: 2, ..first });
        assert_eq!(bucket.count, 2);
        assert_eq!(bucket.hits[1].bodyID, 2);
    }

    #[test]
    fn recorded_rays_match() {
        let _hold = hold_jolt();

        let offgrid = run_scene(|scene| {
            let mut map = vec![25.0; 256 * 256];
            map[10 * 256 + 10] = 0.0;
            map[10 * 256 + 11] = 0.0;
            map[11 * 256 + 10] = 0.0;
            map[11 * 256 + 11] = 4.0;
            scene.set_height_map(&map)?;
            let origin = [10.5, 10.5, 5000.0];
            let direction = [0.0, 0.0, -1.0];
            let closest = scene.ray_cast(origin, direction, 10000.0, QUERY_TERRAIN)?;
            let mut all = [SceneRayHit {
                body: 0,
                user_data: 0,
                child_user_data: 0,
                sub_shape: 0,
                point: [0.0; 3],
                normal: [0.0; 3],
                distance: 0.0,
            }; 4];
            let n = scene.ray_cast_all(origin, direction, 10000.0, QUERY_TERRAIN, &mut all)?;
            let mut nan = origin;
            nan[0] = f32::NAN;
            let rejected = scene.ray_cast(nan, direction, 10000.0, QUERY_TERRAIN)?;
            Ok((closest, n, all[0], rejected, scene.calls.clone()))
        });
        let (closest, n, first, rejected, calls) = offgrid;
        assert!(
            rejected.is_none(),
            "NaN origin reported a hit\n{}",
            calls.join("\n")
        );
        let Some(closest) = closest else {
            panic!("off-grid RayCast missed\n{}", calls.join("\n"));
        };
        assert!(n >= 1, "off-grid RayCastAll missed\n{}", calls.join("\n"));
        assert_eq!(
            closest.point[2].to_bits(),
            u32::from_str_radix(
                fixture_word(
                    include_str!("../../../fixtures/jolt-record/rest.txt"),
                    "ray"
                ),
                16
            )
            .unwrap(),
            "off-grid RayCast point Z\n{}",
            calls.join("\n")
        );
        assert_eq!(
            closest.point[0].to_bits(),
            0x4128_0000,
            "off-grid RayCast point X"
        );
        assert_eq!(
            closest.point[1].to_bits(),
            0x4128_0000,
            "off-grid RayCast point Y"
        );
        assert_eq!(
            (
                first.point[0].to_bits(),
                first.point[1].to_bits(),
                first.point[2].to_bits(),
                first.distance.to_bits(),
            ),
            (
                closest.point[0].to_bits(),
                closest.point[1].to_bits(),
                closest.point[2].to_bits(),
                closest.distance.to_bits(),
            ),
            "off-grid RayCastAll first kept hit\n{}",
            calls.join("\n")
        );

        let text = std::fs::read_to_string(fixture("jolt-record/analytic-envelope.txt"))
            .expect("analytic envelope");
        let mut shapes = Vec::new();
        let mut rays = Vec::new();
        for line in text.lines() {
            let t: Vec<&str> = line.split_whitespace().collect();
            if t.first() == Some(&"shape") && t.get(3) == Some(&"0") {
                shapes.push((
                    t[1].to_string(),
                    t[5].parse::<u64>().expect("local id"),
                    [hex_f32(t[7]), hex_f32(t[8]), hex_f32(t[9])],
                    [hex_f32(t[11]), hex_f32(t[12]), hex_f32(t[13])],
                ));
            }
            if t.first() == Some(&"ray") && t.get(2) == Some(&"heartbeats") && t.len() > 27 {
                rays.push((
                    t[1].to_string(),
                    [hex_f32(t[5]), hex_f32(t[6]), hex_f32(t[7])],
                    [hex_f32(t[9]), hex_f32(t[10]), hex_f32(t[11])],
                    hex_f32(t[13]),
                    t[17].parse::<u64>().expect("consumer"),
                    [hex_f32(t[19]), hex_f32(t[20]), hex_f32(t[21])],
                    [hex_f32(t[23]), hex_f32(t[24]), hex_f32(t[25])],
                    hex_f32(t[27]),
                ));
            }
        }
        assert_eq!(shapes.len(), 3, "static analytic shapes");
        assert_eq!(rays.len(), 3, "analytic rays");

        let analytic = run_scene(move |scene| {
            for (name, local, pos, size) in &shapes {
                let kind = if name.starts_with("box") {
                    AnalyticKind::Box
                } else if name.starts_with("sphere") {
                    AnalyticKind::Sphere
                } else if name.starts_with("cylinder") {
                    AnalyticKind::Cylinder
                } else {
                    return Err(NativeError::Bounds);
                };
                scene.add_analytic_static(kind, *size, *pos, *local)?;
            }
            let mut out = Vec::new();
            for (name, start, dir, length, consumer, pos, normal, depth) in rays {
                let closest = scene.ray_cast(start, dir, length, QUERY_DEFAULT)?;
                let mut all = [SceneRayHit {
                    body: 0,
                    user_data: 0,
                    child_user_data: 0,
                    sub_shape: 0,
                    point: [0.0; 3],
                    normal: [0.0; 3],
                    distance: 0.0,
                }; 4];
                let n = scene.ray_cast_all(start, dir, length, QUERY_DEFAULT, &mut all)?;
                let terrain = scene.ray_cast(start, dir, length, QUERY_TERRAIN)?;
                out.push((
                    name, closest, n, all[0], terrain, consumer, pos, normal, depth,
                ));
            }
            Ok((out, scene.calls.clone()))
        });
        let (rows, calls) = analytic;
        for (name, closest, n, first, terrain, consumer, pos, normal, depth) in rows {
            assert!(
                terrain.is_none(),
                "{name} terrain filter hit a static\n{}",
                calls.join("\n")
            );
            let Some(closest) = closest else {
                panic!("{name} RayCast missed\n{}", calls.join("\n"));
            };
            assert!(n >= 1, "{name} RayCastAll missed\n{}", calls.join("\n"));
            let point = [pos[0].to_bits(), pos[1].to_bits(), pos[2].to_bits()];
            let face = [
                normal[0].to_bits(),
                normal[1].to_bits(),
                normal[2].to_bits(),
            ];
            assert_hit(&closest, point, face, depth.to_bits(), consumer);
            assert_hit(&first, point, face, depth.to_bits(), consumer);
        }
    }

    #[test]
    fn contact_log_keeps_a_new_contact_and_drops_past_the_cap() {
        // The crate's shared limit lock: this drain reports the same
        // `physics.contacts` drop id the collision admission and the scene
        // ring tests count.
        let _limits = crate::terrain::test_refusal_lock();
        let log = ContactLog::new();
        log.watch(1, false);
        log.watch(2, false);
        log.push(1, 2, PHASE_BEGIN);
        log.push(1, 2, PHASE_PERSIST);
        log.push(1, 2, PHASE_END);
        let reports = log.drain();
        assert_eq!(
            reports,
            vec![
                ReportedContact::Begin { a: 1, b: 2 },
                ReportedContact::End { a: 1, b: 2 },
            ]
        );
        log.watch(1, true);
        log.push(1, 2, PHASE_PERSIST);
        assert_eq!(log.drain(), vec![ReportedContact::Persist { a: 1, b: 2 }]);
        let before = contact_drops();
        for n in 0..CONTACT_CAP {
            let id = u32::try_from(n).unwrap_or(0);
            log.push(1, id, PHASE_BEGIN);
        }
        log.push(1, 7, PHASE_BEGIN);
        let kept = log.drain();
        assert_eq!(kept.len(), CONTACT_CAP);
        assert!(contact_drops() >= before.saturating_add(1));
    }

    fn contact_drops() -> u64 {
        let needle = "ferroan_limit_hits_total{limit=\"physics.contacts\",action=\"drop\"} ";
        ferroan_diag::metrics()
            .lines()
            .find_map(|line| line.strip_prefix(needle)?.parse().ok())
            .unwrap_or(0)
    }

    /// Pin9 starts the cast's clock after `lock (_simLock)`
    /// (`JoltPhysicsBackend.RayCasts.cs` 249 and 287–290). A cast that waits
    /// 30 ms for the lock still has its whole 5 ms and hits the box.
    #[test]
    fn a_cast_that_waits_for_the_native_lock_keeps_its_budget() {
        let (local, cut_short) = run_scene(|scene| {
            scene.add_analytic_static(
                AnalyticKind::Box,
                [1.0, 1.0, 1.0],
                [64.5, 64.5, 40.0],
                7201,
            )?;
            let (held_tx, held_rx) = std::sync::mpsc::channel();
            let holder = std::thread::spawn(move || {
                let _guard = system_lock();
                let _ = held_tx.send(());
                std::thread::sleep(std::time::Duration::from_millis(30));
            });
            held_rx.recv().expect("lock taken");
            let mut hits = [SceneRayHit::default(); 4];
            let found = scene.ray_cast_limited(
                [64.5, 64.5, 50.0],
                [0.0, 0.0, -1.0],
                30.0,
                CastStop {
                    filter: crate::camera_ray::CAMERA_FILTER_BITS,
                    max_tested: 1024,
                    budget: std::time::Duration::from_millis(5),
                },
                &mut hits,
            )?;
            holder.join().expect("holder");
            let local = (found.kept > 0).then_some(hits[0].user_data);
            Ok((local, found.cut_short))
        });
        assert!(!cut_short, "the wait for the lock was charged to the cast");
        assert_eq!(local, Some(7201));
    }

    /// A restored one-metre box at Z = 40 under a dynamic half-metre box
    /// dropped from Z = 42. Pin9 creates a volume detector with
    /// `IsSensor` (`JoltPrim.cs` 577–578, `JoltPhysicsBackend.cs` 2085), so
    /// the box falls through it. A solid box stops it at Z = 41.
    #[test]
    fn a_restored_volume_detector_lets_a_falling_box_through() {
        let _hold = hold_jolt();
        let settle = |sensor: bool| {
            run_scene(move |scene| {
                let placed = scene.sync_prims(
                    &[],
                    &[ScenePrim {
                        local: 9001,
                        shape: crate::ScenePrimShape::Analytic(crate::AnalyticShape::Box {
                            half: [0.5; 3],
                        }),
                        position: [128.0, 128.0, 40.0],
                        rotation: [0.0, 0.0, 0.0, 1.0],
                        sensor,
                        phantom: false,
                        physical: false,
                        convex: false,
                        dynamics: None,
                        link_root: 9001,
                        friction: 0.6,
                        restitution: 0.5,
                    }],
                );
                assert_eq!(placed, 1);
                scene.add_wood_box([0.5; 3], [128.0, 128.0, 42.0], true, 1.0)?;
                let samples = step_more(scene, 40);
                Ok(samples.last().expect("samples")[0].0.position[2])
            })
        };
        let solid = settle(false);
        assert!((solid - 41.0).abs() < 0.05, "solid box rests at {solid}");
        let through = settle(true);
        assert!(through < 39.0, "the detector stopped the box at {through}");
    }

    /// `HandleTable` (`JoltPhysicsBackend.cs` 5404–5451): a new slot starts
    /// at generation one, a removed slot goes up one generation and joins
    /// the back of the free queue, 255 wraps to 1, and a stale handle
    /// removes nothing.
    #[test]
    fn handle_slots_reuse_freed_slots_as_the_handle_table_does() {
        let mut slots = HandleSlots::default();
        assert_eq!(slots.add(), 0x0100_0000);
        assert_eq!(slots.add(), 0x0100_0001);
        assert_eq!(slots.add(), 0x0100_0002);
        assert!(slots.remove(0x0100_0001));
        assert!(slots.remove(0x0100_0000));
        assert!(!slots.remove(0x0100_0000), "a stale handle");
        assert!(!slots.remove(0x0200_0000), "a freed slot's next generation");
        assert!(!slots.remove(0x0000_0002), "generation zero");
        assert!(!slots.remove(0x0100_0009), "a slot never opened");
        assert_eq!(slots.add(), 0x0200_0001);
        assert_eq!(slots.add(), 0x0200_0000);
        assert_eq!(slots.add(), 0x0100_0003);
        let mut handle = 0x0100_0003;
        for _ in 0..255 {
            assert!(slots.remove(handle));
            handle = slots.add();
        }
        assert_eq!(handle, 0x0100_0003, "255 wraps to 1, never 0");
    }

    /// The review's case: the only restored prim is removed and a new one
    /// takes its place. Pin9's ray reports `0x01000000` for the first and
    /// `0x02000000` for the replacement (`JoltPhysicsBackend.cs` 2242,
    /// 5404–5418 and 5450–5451).
    #[test]
    fn a_replaced_prim_takes_the_freed_slot_one_generation_on() {
        let _hold = hold_jolt();
        let bodies = run_scene(|scene| {
            let prim = |local| ScenePrim {
                local,
                shape: crate::ScenePrimShape::Analytic(crate::AnalyticShape::Box {
                    half: [0.5; 3],
                }),
                position: [64.5, 64.5, 40.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
                sensor: false,
                phantom: false,
                physical: false,
                convex: false,
                dynamics: None,
                link_root: local,
                friction: 0.6,
                restitution: 0.5,
            };
            let mut seen = Vec::new();
            for (remove, place) in [(vec![], 7301), (vec![7301], 7302), (vec![], 7302)] {
                assert_eq!(scene.sync_prims(&remove, &[prim(place)]), 1);
                let hit = scene
                    .ray_cast(
                        [64.5, 64.5, 50.0],
                        [0.0, 0.0, -1.0],
                        30.0,
                        crate::camera_ray::CAMERA_FILTER_BITS,
                    )?
                    .expect("hit");
                seen.push((hit.user_data, hit.body));
            }
            Ok(seen)
        });
        assert_eq!(
            bodies,
            vec![
                (7301, 0x0100_0000),
                (7302, 0x0200_0000),
                (7302, 0x0300_0000)
            ]
        );
    }

    /// C#'s `MarkLinksetDirty` dedupes through its `HashSet<JoltPrim>`
    /// (`JoltScene.cs` 2499, 2743–2746): however many entries one simulate
    /// marks, the drain rebuilds each root once. Ferroan keeps the mark
    /// order in a vector and does the O(1) duplicate check with a set
    /// mirror, so a density batch over distinct roots stays linear on the
    /// physics thread instead of scanning the growing list per entry.
    #[test]
    fn a_root_marked_twice_rebuilds_once_at_the_drain() {
        let _hold = hold_jolt();
        let (marks, rebuilds, mass) = run_scene(|scene| {
            // A welded pair: a dynamic 1 m root and a 0.5 m child beside it,
            // as the materials recording places them. The sync's own weld
            // rebuild notes once.
            let prim = |local: u32, root: u32, half: [f32; 3], pos: [f32; 3]| ScenePrim {
                local,
                shape: crate::ScenePrimShape::Analytic(crate::AnalyticShape::Box { half }),
                position: pos,
                rotation: [0.0, 0.0, 0.0, 1.0],
                sensor: false,
                phantom: false,
                physical: true,
                convex: false,
                dynamics: Some(crate::PrimDynamics {
                    density: 1000.0,
                    gravity_modifier: 1.0,
                    buoyancy: 0.0,
                }),
                link_root: root,
                friction: 0.6,
                restitution: 0.5,
            };
            let placed = scene.sync_prims(
                &[],
                &[
                    prim(9101, 9101, [0.5; 3], [128.0, 128.0, 40.0]),
                    prim(9102, 9101, [0.25; 3], [129.0, 128.0, 40.0]),
                ],
            );
            assert_eq!(placed, 2);
            // `sync_prims` defers the child weld to `drain_dirty_links`;
            // drain it first so 9101 is already a compound when the density
            // setters run.
            scene.drain_dirty_links();
            // Density on the child and on the compound root: both mark root
            // 9101, and the second mark must not grow the order list.
            assert_eq!(scene.set_prim_density(9102, 1500.0), PrimSet::Applied);
            assert_eq!(scene.set_prim_density(9101, 2000.0), PrimSet::Applied);
            let marks = (scene.dirty_roots.len(), scene.dirty_seen.len());
            // The drain at the top of the next simulate rebuilds the root.
            scene.advance(1, 1.0 / 11.0, 6)?;
            let rebuilds = scene
                .calls
                .iter()
                .filter(|call| call.starts_with("RebuildCompound"))
                .count();
            let mass = scene.prim_read(9101).expect("read").mass;
            Ok((marks, rebuilds, mass))
        });
        assert_eq!(marks, (1, 1), "one root, marked twice");
        assert_eq!(rebuilds, 2, "the sync's weld plus the drain's one rebuild");
        // `LinksetMass`: the root's 1 m³ at 20.0 kg/m³ plus the child's
        // 0.125 m³ at 15.0, both exact in f32.
        assert_eq!(mass, Some(21.875));
    }

    /// The linkset recording walked beat by beat
    /// (`fixtures/jolt-record/linkset.txt`): a physical linkset of two uncut
    /// boxes, one of density 1000 and one of 500 turned a quarter turn about Z
    /// 1.5 m east, placed lone, linked a heartbeat later, spun four heartbeats
    /// before a delink while it falls. Pin9's harness ran it at 11 Hz with 45
    /// physics steps per second on `det-886e0886-linux-x64`.
    ///
    /// Every state, count, carry number and ray reply is compared bit for bit,
    /// a welded child's state line carrying the velocity cache the weld took
    /// from its body, and the row's own rules are asserted on the numbers the
    /// Rust side read: the linkset was spinning, the part was at its offset,
    /// the part goes on within 0.05 m/s of the root's velocity plus the cross
    /// of the spin and that offset, and more than 1 m/s away from the root's
    /// velocity alone. A delink that only took the root's velocity, one made
    /// while the linkset was still, a weld made inline at the `link`, a weld
    /// that cached the wrong velocity, a centre of mass at the root's origin,
    /// a mass that summed the compound's own volume, and a shape count that
    /// forgot the compound or the released one all fail here. The corner ray
    /// is the child's transform: 0.6 m east of its centre, it meets the turned
    /// cube's corner and misses an unturned one.
    #[test]
    fn a_linkset_replays_its_weld_spin_and_delink() {
        let _hold = hold_jolt();
        let text = include_str!("../../../fixtures/jolt-record/linkset.txt");

        /// One part's placement, as its `shape` line gives it.
        struct Placement {
            local: u32,
            prim: crate::ScenePrim,
        }
        /// One part's actor readout at one beat.
        struct State {
            beat: usize,
            name: String,
            local: u32,
            body: bool,
            welded: bool,
            position: [f32; 3],
            rotation: [f32; 4],
            velocity: [f32; 3],
            angular: [f32; 3],
            mass: f32,
            body_mass: f32,
            center: [f32; 3],
        }
        /// One beat's `counts` line.
        struct Count {
            bodies: usize,
            shapes: usize,
        }
        /// What a beat asked the scene to do, in the order it asked.
        enum Beat {
            State(State),
            Count(Count),
            Link {
                child: u32,
                root: u32,
            },
            Spin {
                local: u32,
                angular: [f32; 3],
            },
            Delink {
                local: u32,
            },
            Carry {
                rootvel: [f32; 3],
                roots: [f32; 3],
                offset: [f32; 3],
                partvel: [f32; 3],
            },
        }
        /// One ray round: the rays queued at a beat and the replies their
        /// simulate gave, in callback order.
        struct Round {
            rays: Vec<(String, crate::camera_ray::CameraRay)>,
            replies: Vec<(String, crate::camera_ray::CameraReply)>,
        }

        let hex = |word: &str| u32::from_str_radix(word, 16).expect("hex bits");
        let bits = |value: f32| value.to_bits();
        let words: Vec<Vec<&str>> = text.lines().map(|line| line.split(' ').collect()).collect();
        let field = |line: &[&str], name: &str| -> usize {
            line.iter()
                .position(|word| *word == name)
                .map(|index| index + 1)
                .unwrap_or_else(|| panic!("the line has no {name}: {line:?}"))
        };
        let triple = |line: &[&str], name: &str| -> [f32; 3] {
            let start = field(line, name);
            std::array::from_fn(|index| f32::from_bits(hex(line[start + index])))
        };
        let quad = |line: &[&str], name: &str| -> [f32; 4] {
            let start = field(line, name);
            std::array::from_fn(|index| f32::from_bits(hex(line[start + index])))
        };
        let value = |key: &str| -> String {
            words
                .iter()
                .find(|line| line.first().copied() == Some(key))
                .map(|line| line[1].to_owned())
                .unwrap_or_else(|| panic!("no {key} line"))
        };

        assert_eq!(value("format"), "1");
        assert_eq!(value("scenario"), "linkset");
        assert_eq!(value("baseline"), "det-886e0886-linux-x64");
        assert_eq!(value("rate_hz"), "11");
        assert_eq!(value("physics_rate_hz"), "45");
        let heartbeats: usize = value("heartbeats").parse().expect("heartbeats");
        assert_eq!(heartbeats, 16);
        let terrain = f32::from_bits(hex(&value("terrain")));

        let mut placements: Vec<Placement> = Vec::new();
        let mut beats: Vec<Vec<Beat>> = (0..heartbeats).map(|_| Vec::new()).collect();
        let mut rounds: Vec<Round> = Vec::new();
        for line in &words {
            match line.first().copied() {
                Some("shape") => {
                    let size = triple(line, "size");
                    placements.push(Placement {
                        local: line[1].parse().expect("local"),
                        // The harness's wood material: friction 0.6, which the
                        // recording does not carry. The parts never meet
                        // anything here, so it is unobservable.
                        prim: crate::ScenePrim {
                            local: line[1].parse().expect("local"),
                            shape: crate::ScenePrimShape::Analytic(crate::AnalyticShape::Box {
                                half: [size[0] * 0.5, size[1] * 0.5, size[2] * 0.5],
                            }),
                            position: triple(line, "pos"),
                            rotation: quad(line, "rot"),
                            sensor: false,
                            phantom: false,
                            physical: true,
                            convex: false,
                            dynamics: Some(crate::PrimDynamics {
                                density: f32::from_bits(hex(line[field(line, "density")])),
                                gravity_modifier: 1.0,
                                buoyancy: 0.0,
                            }),
                            link_root: line[field(line, "link")].parse().expect("link"),
                            friction: 0.6,
                            restitution: f32::from_bits(hex(line[field(line, "restitution")])),
                        },
                    });
                }
                Some("state") => {
                    let beat: usize = line[1].parse().expect("beat");
                    beats[beat].push(Beat::State(State {
                        beat,
                        name: line[2].to_owned(),
                        local: line[3].parse().expect("local"),
                        body: line[5] == "1",
                        welded: line[7] == "1",
                        position: triple(line, "pos"),
                        rotation: quad(line, "rot"),
                        velocity: triple(line, "vel"),
                        angular: triple(line, "ang"),
                        mass: f32::from_bits(hex(line[field(line, "mass")])),
                        body_mass: f32::from_bits(hex(line[field(line, "bodymass")])),
                        center: triple(line, "com"),
                    }));
                }
                Some("counts") => {
                    let beat: usize = line[1].parse().expect("beat");
                    beats[beat].push(Beat::Count(Count {
                        bodies: line[field(line, "bodies")].parse().expect("bodies"),
                        shapes: line[field(line, "shapes")].parse().expect("shapes"),
                    }));
                }
                Some("link") => {
                    let beat: usize = line[1].parse().expect("beat");
                    beats[beat].push(Beat::Link {
                        child: line[2].parse().expect("child"),
                        root: line[3].parse().expect("root"),
                    });
                }
                Some("spin") => {
                    let beat: usize = line[1].parse().expect("beat");
                    beats[beat].push(Beat::Spin {
                        local: line[2].parse().expect("local"),
                        angular: [
                            f32::from_bits(hex(line[3])),
                            f32::from_bits(hex(line[4])),
                            f32::from_bits(hex(line[5])),
                        ],
                    });
                }
                Some("delink") => {
                    let beat: usize = line[1].parse().expect("beat");
                    beats[beat].push(Beat::Delink {
                        local: line[2].parse().expect("local"),
                    });
                }
                Some("carry") => {
                    let beat: usize = line[1].parse().expect("beat");
                    beats[beat].push(Beat::Carry {
                        rootvel: triple(line, "rootvel"),
                        roots: triple(line, "roots"),
                        offset: triple(line, "offset"),
                        partvel: triple(line, "partvel"),
                    });
                }
                Some("round") => rounds.push(Round {
                    rays: Vec::new(),
                    replies: Vec::new(),
                }),
                Some("ray") => {
                    let round = rounds.last_mut().expect("a round");
                    round.rays.push((
                        line[1].to_owned(),
                        crate::camera_ray::CameraRay {
                            origin: [
                                f32::from_bits(hex(line[3])),
                                f32::from_bits(hex(line[4])),
                                f32::from_bits(hex(line[5])),
                            ],
                            direction: [
                                f32::from_bits(hex(line[7])),
                                f32::from_bits(hex(line[8])),
                                f32::from_bits(hex(line[9])),
                            ],
                            length: f32::from_bits(hex(line[11])),
                        },
                    ));
                }
                Some("reply") => {
                    let round = rounds.last_mut().expect("a round");
                    round.replies.push((
                        line[1].to_owned(),
                        crate::camera_ray::CameraReply {
                            hit: line[3] == "1",
                            position_bits: [hex(line[5]), hex(line[6]), hex(line[7])],
                            id: line[9].parse().expect("id"),
                            depth_bits: hex(line[11]),
                            normal_bits: [hex(line[13]), hex(line[14]), hex(line[15])],
                        },
                    ));
                }
                _ => {}
            }
        }
        assert_eq!(placements.len(), 2);
        assert_eq!(rounds.len(), 2);
        assert!(
            rounds
                .iter()
                .all(|round| round.rays.len() == round.replies.len())
        );
        let root = placements[0].local;
        let child = placements[1].local;
        assert_ne!(root, child);

        let dt = 1.0 / HEARTBEAT_HZ as f32;
        let config = ferroan_config::Config::parse(
            "[Startup]\nphysics = Jolt\n[Jolt]\nPhysicsStepRate = 45\n",
        )
        .expect("config");
        let physics = crate::Physics::start_unbudgeted(&config, dt).expect("physics thread");
        physics
            .set_scene_terrain(&vec![terrain; REGION_METRES.pow(2)])
            .expect("terrain");
        // Setup places each part as its own root, as `AddPart` without a link
        // leaves it; the `link` line is what joins them.
        let placed: Vec<crate::ScenePrim> = placements.iter().map(|part| part.prim).collect();
        assert_eq!(
            physics.sync_scene_prims(Vec::new(), placed).expect("sync"),
            placements.len()
        );

        // Every mismatch is collected and reported once, so one run says all of
        // them. Macros, not closures: the comparisons borrow `wrong` as they go.
        let mut wrong: Vec<String> = Vec::new();
        macro_rules! note {
            ($($arg:tt)*) => { wrong.push(format!($($arg)*)) };
        }
        // Component by component, on the bits. `!=` on an `f32` reports +0.0
        // and -0.0 equal, and this replay's contract — its own doc comment and
        // docs/TESTING.md — is that every state and carry number is compared
        // bit for bit, as `mass` and `body_mass` below already are. A sign of
        // zero the Rust readout got wrong would otherwise pass.
        macro_rules! same {
            ($label:expr, $got:expr, $want:expr) => {{
                let got: [f32; 3] = $got;
                let want: [f32; 3] = $want;
                if [bits(got[0]), bits(got[1]), bits(got[2])]
                    != [bits(want[0]), bits(want[1]), bits(want[2])]
                {
                    note!(
                        "{}: got {:08X},{:08X},{:08X} want {:08X},{:08X},{:08X}",
                        $label,
                        bits(got[0]),
                        bits(got[1]),
                        bits(got[2]),
                        bits(want[0]),
                        bits(want[1]),
                        bits(want[2])
                    );
                }
            }};
        }

        // One ray round per beat, in the order the recording cast them.
        let mut round_of: Vec<Option<usize>> = vec![None; heartbeats];
        let mut round_beat = 0usize;
        for line in &words {
            if line.first().copied() == Some("round") {
                round_of[line[1].parse::<usize>().expect("beat")] = Some(round_beat);
                round_beat += 1;
            }
        }
        let mut waiting: Vec<(
            String,
            std::sync::mpsc::Receiver<crate::camera_ray::CameraReply>,
        )> = Vec::new();

        for beat in 0..heartbeats {
            for event in &beats[beat] {
                match event {
                    Beat::State(recorded) => {
                        let Some(state) = physics.scene_prim_state(recorded.local).expect("read")
                        else {
                            note!(
                                "beat {} {}: local {} is not in the scene",
                                recorded.beat,
                                recorded.name,
                                recorded.local
                            );
                            continue;
                        };
                        let label = format!("beat {} {}", recorded.beat, recorded.name);
                        if state.body != recorded.body {
                            note!("{label} body: got {} want {}", state.body, recorded.body);
                        }
                        if state.welded != recorded.welded {
                            note!(
                                "{label} welded: got {} want {}",
                                state.welded,
                                recorded.welded
                            );
                        }
                        same!(format!("{label} pos"), state.position, recorded.position);
                        // As `same!`: the four components on their bits, so a
                        // sign of zero in a rotation component cannot pass.
                        if [
                            bits(state.rotation[0]),
                            bits(state.rotation[1]),
                            bits(state.rotation[2]),
                            bits(state.rotation[3]),
                        ] != [
                            bits(recorded.rotation[0]),
                            bits(recorded.rotation[1]),
                            bits(recorded.rotation[2]),
                            bits(recorded.rotation[3]),
                        ] {
                            note!(
                                "{label} rot: got {:08X},{:08X},{:08X},{:08X} want {:08X},{:08X},{:08X},{:08X}",
                                bits(state.rotation[0]),
                                bits(state.rotation[1]),
                                bits(state.rotation[2]),
                                bits(state.rotation[3]),
                                bits(recorded.rotation[0]),
                                bits(recorded.rotation[1]),
                                bits(recorded.rotation[2]),
                                bits(recorded.rotation[3])
                            );
                        }
                        // A welded child's line carries the cache the weld
                        // took from its body, as the pin's getters answer the
                        // same fields (JoltPrim.cs 1571–1573, 1594–1596), so
                        // every state's velocity and spin is compared.
                        same!(format!("{label} vel"), state.velocity, recorded.velocity);
                        same!(format!("{label} ang"), state.angular, recorded.angular);
                        if bits(state.mass) != bits(recorded.mass) {
                            note!(
                                "{label} mass: got {:08X} ({}) want {:08X} ({})",
                                bits(state.mass),
                                state.mass,
                                bits(recorded.mass),
                                recorded.mass
                            );
                        }
                        if bits(state.body_mass) != bits(recorded.body_mass) {
                            note!(
                                "{label} bodymass: got {:08X} ({}) want {:08X} ({})",
                                bits(state.body_mass),
                                state.body_mass,
                                bits(recorded.body_mass),
                                recorded.body_mass
                            );
                        }
                        same!(
                            format!("{label} com"),
                            state.center_of_mass,
                            recorded.center
                        );
                    }
                    Beat::Count(recorded) => {
                        let counts = physics.scene_counts().expect("counts");
                        if counts.bodies != recorded.bodies || counts.shapes != recorded.shapes {
                            note!(
                                "beat {beat} counts: got bodies {} shapes {} want bodies {} shapes {}",
                                counts.bodies,
                                counts.shapes,
                                recorded.bodies,
                                recorded.shapes
                            );
                        }
                    }
                    Beat::Link { child, root } => {
                        if !physics.link_scene_prim(*child, *root).expect("link") {
                            note!("beat {beat}: the link was refused");
                        }
                    }
                    Beat::Spin { local, angular } => {
                        if !physics
                            .set_scene_prim_angular(*local, *angular)
                            .expect("spin")
                        {
                            note!("beat {beat}: the spin was refused");
                        }
                    }
                    Beat::Delink { local } => {
                        if !physics.delink_scene_prim(*local).expect("delink") {
                            note!("beat {beat}: the delink was refused");
                        }
                    }
                    Beat::Carry {
                        rootvel,
                        roots,
                        offset,
                        partvel,
                    } => {
                        let label = format!("beat {beat} carry");
                        let Some(from_root) = physics.scene_prim_state(root).expect("read") else {
                            note!("{label}: the root is not in the scene");
                            continue;
                        };
                        let Some(from_part) = physics.scene_prim_state(child).expect("read") else {
                            note!("{label}: the part is not in the scene");
                            continue;
                        };
                        same!(format!("{label} rootvel"), from_root.velocity, *rootvel);
                        same!(format!("{label} roots"), from_root.angular, *roots);
                        let delta = [
                            from_part.position[0] - from_root.position[0],
                            from_part.position[1] - from_root.position[1],
                            from_part.position[2] - from_root.position[2],
                        ];
                        same!(format!("{label} offset"), delta, *offset);
                        same!(format!("{label} partvel"), from_part.velocity, *partvel);
                        // DelinkSpinTests.cs 60-65, on the numbers the Rust
                        // read: it was spinning, the offset is the part's, the
                        // part goes on at the root's velocity plus the spin's
                        // share at that offset, and that is more than the
                        // root's velocity alone.
                        if roots[2] <= 1.0 {
                            note!("{label}: the linkset was not spinning ({roots:?})");
                        }
                        let length = crate::vehicle_math::len_squared(delta).sqrt();
                        if (length - 1.5).abs() > 0.1 {
                            note!("{label}: the part is not 1.5 m from the root ({length})");
                        }
                        let carry = crate::vehicle_math::cross(*roots, delta);
                        let expected = [
                            rootvel[0] + carry[0],
                            rootvel[1] + carry[1],
                            rootvel[2] + carry[2],
                        ];
                        let off = crate::vehicle_math::len_squared([
                            from_part.velocity[0] - expected[0],
                            from_part.velocity[1] - expected[1],
                            from_part.velocity[2] - expected[2],
                        ])
                        .sqrt();
                        if off >= 0.05 {
                            note!(
                                "{label}: part velocity {:?}, expected {expected:?}",
                                from_part.velocity
                            );
                        }
                        let alone = crate::vehicle_math::len_squared([
                            from_part.velocity[0] - rootvel[0],
                            from_part.velocity[1] - rootvel[1],
                            from_part.velocity[2] - rootvel[2],
                        ])
                        .sqrt();
                        if alone <= 1.0 {
                            note!("{label}: the part only took the root's linear velocity");
                        }
                    }
                }
            }
            // The rays this beat queued, answered by the heartbeat below, as
            // DrainCameraRays answers them at the top of the simulate.
            if let Some(index) = round_of[beat] {
                for (name, ray) in &rounds[index].rays {
                    let rx = physics.camera_ray(*ray);
                    assert!(
                        rx.try_recv().is_err(),
                        "{name} answered before the heartbeat"
                    );
                    waiting.push((name.clone(), rx));
                }
            }
            physics.heartbeat(f64::from(dt)).expect("heartbeat");
            if let Some(index) = round_of[beat] {
                let round = &rounds[index];
                assert_eq!(waiting.len(), round.replies.len());
                for ((name, rx), (want_name, want)) in waiting.drain(..).zip(&round.replies) {
                    assert_eq!(&name, want_name, "callback order");
                    let got = rx.try_recv().expect("answered on the next heartbeat");
                    if got != *want {
                        note!("beat {beat} {name}: got {got:?} want {want:?}");
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// The cylinder linkset recording walked beat by beat
    /// (`fixtures/jolt-record/linkset-cyl.txt`): a physical linkset of two
    /// uncut cylinders, an upright root of density 1000 and a child of 500
    /// tipped a quarter turn about X 1.5 m north of it, placed lone, linked a
    /// heartbeat later, spun and then delinked, over seven heartbeats at 11 Hz
    /// with 45 physics steps per second.
    ///
    /// Every part in `linkset.txt` is an axis-aligned box, whose axis
    /// correction is the identity, so nothing there tells a readout that
    /// applied a correction from one that never did. A cylinder is the one
    /// analytic shape the pin cooks with a correction that is not the identity
    /// (`JoltScene.cs` 1250–1259: +90 degrees about X, because Jolt's cylinder
    /// axis is Y and an SL cylinder's is Z), and this recording pins the reads
    /// of `scene_prim_state` that turn on it: the body orientation the part is
    /// created with (`BodyOrientationOf`, `JoltPrim.cs` 237), the prim rotation
    /// the drain hands back with the correction undone (`ApplyStepState`, 693),
    /// and the pose the actor keeps until its body has been drained
    /// (1046–1075, written at 225–228, 1535–1536 and 2010–2011) — which is the
    /// pose the delink creates the part's body back at, and the one a rebuild's
    /// child is laid out from (2119).
    ///
    /// Every state, count and carry number is compared component by component
    /// on its bits. A readout that dropped the correction fails on the lone
    /// parts, on the welded root and on the child the delink gives its body
    /// back, and one that kept the entry's copy while the weld part lost it
    /// fails on the welded beats: both are in the mutation table in
    /// `docs/found/Q142.md`. Two adjacent paths
    /// this recording cannot reach are recorded there with their green
    /// mutations: the compound's layout, because nothing here touches anything
    /// and a torque-free spin never reads an inertia, and the centre of mass's
    /// own turn, because every analytic shape's centre of mass is its origin.
    /// The centres are still compared against the pin's, each part's and the
    /// linkset's mass-weighted one, and the carry compares the delink's four
    /// numbers rather than a total.
    #[test]
    fn a_cylinder_linkset_reads_its_axis_correction_back() {
        let _hold = hold_jolt();
        let text = include_str!("../../../fixtures/jolt-record/linkset-cyl.txt");

        /// One part's placement, as its `shape` line gives it.
        struct Placement {
            local: u32,
            prim: crate::ScenePrim,
        }
        /// One part's actor readout at one beat.
        struct State {
            beat: usize,
            name: String,
            local: u32,
            body: bool,
            welded: bool,
            position: [f32; 3],
            rotation: [f32; 4],
            velocity: [f32; 3],
            angular: [f32; 3],
            mass: f32,
            body_mass: f32,
            center: [f32; 3],
        }
        /// One beat's `counts` line.
        struct Count {
            bodies: usize,
            shapes: usize,
        }
        /// What a beat asked the scene to do, in the order it asked.
        enum Beat {
            State(State),
            Count(Count),
            Link {
                child: u32,
                root: u32,
            },
            Spin {
                local: u32,
                angular: [f32; 3],
            },
            Delink {
                local: u32,
            },
            Carry {
                rootvel: [f32; 3],
                roots: [f32; 3],
                offset: [f32; 3],
                partvel: [f32; 3],
            },
        }

        /// `PrimHasNoCuts` (`JoltScene.cs` 2224–2228): an uncut prim, which is
        /// what the analytic fast path takes.
        fn no_cuts() -> crate::PrimCuts {
            crate::PrimCuts {
                profile_begin: 0,
                profile_end: 0,
                profile_hollow: 0,
                path_twist: 0,
                path_twist_begin: 0,
                path_begin: 0,
                path_end: 0,
                path_taper_x: 0,
                path_taper_y: 0,
                path_scale_x: 100,
                path_scale_y: 100,
                path_shear_x: 0,
                path_shear_y: 0,
            }
        }

        let hex = |word: &str| u32::from_str_radix(word, 16).expect("hex bits");
        let words: Vec<Vec<&str>> = text.lines().map(|line| line.split(' ').collect()).collect();
        let field = |line: &[&str], name: &str| -> usize {
            line.iter()
                .position(|word| *word == name)
                .map(|index| index + 1)
                .unwrap_or_else(|| panic!("the line has no {name}: {line:?}"))
        };
        let triple = |line: &[&str], name: &str| -> [f32; 3] {
            let start = field(line, name);
            std::array::from_fn(|index| f32::from_bits(hex(line[start + index])))
        };
        let quad = |line: &[&str], name: &str| -> [f32; 4] {
            let start = field(line, name);
            std::array::from_fn(|index| f32::from_bits(hex(line[start + index])))
        };
        let value = |key: &str| -> String {
            words
                .iter()
                .find(|line| line.first().copied() == Some(key))
                .map(|line| line[1].to_owned())
                .unwrap_or_else(|| panic!("no {key} line"))
        };
        let hexes = |values: &[f32]| -> String {
            values
                .iter()
                .map(|number| format!("{:08X}", number.to_bits()))
                .collect::<Vec<String>>()
                .join(",")
        };

        assert_eq!(value("format"), "1");
        assert_eq!(value("scenario"), "linkset-cyl");
        assert_eq!(value("baseline"), "det-886e0886-linux-x64");
        assert_eq!(value("rate_hz"), "11");
        assert_eq!(value("physics_rate_hz"), "45");
        let heartbeats: usize = value("heartbeats").parse().expect("heartbeats");
        assert_eq!(heartbeats, 7);
        let terrain = f32::from_bits(hex(&value("terrain")));

        // Every mismatch is collected and reported once, so one run says all of
        // them. A slice and not an array, so the one macro answers a `[f32; 3]`,
        // a `[f32; 4]` and a one-element array, and each component is compared
        // on its bits: `!=` on an `f32` reports +0.0 and -0.0 equal, and this
        // replay compares bit for bit.
        let mut wrong: Vec<String> = Vec::new();
        macro_rules! same {
            ($label:expr, $got:expr, $want:expr) => {{
                let got: &[f32] = &$got;
                let want: &[f32] = &$want;
                if got.len() != want.len()
                    || got
                        .iter()
                        .zip(want)
                        .any(|(one, other)| one.to_bits() != other.to_bits())
                {
                    wrong.push(format!(
                        "{}: got {} want {}",
                        $label,
                        hexes(got),
                        hexes(want)
                    ));
                }
            }};
        }

        let mut placements: Vec<Placement> = Vec::new();
        let mut beats: Vec<Vec<Beat>> = (0..heartbeats).map(|_| Vec::new()).collect();
        for line in &words {
            match line.first().copied() {
                Some("shape") => {
                    let size = triple(line, "size");
                    let local: u32 = line[1].parse().expect("local");
                    let shape = match line[field(line, "kind")] {
                        "box" => crate::ScenePrimShape::Analytic(crate::AnalyticShape::Box {
                            half: [size[0] * 0.5, size[1] * 0.5, size[2] * 0.5],
                        }),
                        // The production classifier and not a hand-built shape:
                        // the region's restore calls `analytic_shape` with the
                        // prim's own profile and path
                        // (ferroan-scene's stored_scene.rs 262), and 0 is
                        // `ProfileShape.Circle` with 16 `Extrusion.Straight`
                        // (PrimitiveBaseShape.cs 40–47, 68–74), the pair
                        // `CookPrimShape`'s cylinder branch takes
                        // (JoltScene.cs 1253). It answers the cylinder with the
                        // axis correction the pin cooked with, which is the
                        // number under test here.
                        "cylinder" => {
                            let cooked = crate::analytic_shape(0, 16, no_cuts(), size)
                                .expect("the cylinder the recording names");
                            assert!(
                                matches!(cooked, crate::AnalyticShape::Cylinder { .. }),
                                "the recording names a cylinder"
                            );
                            crate::ScenePrimShape::Analytic(cooked)
                        }
                        other => panic!("the recording names no such kind: {other}"),
                    };
                    placements.push(Placement {
                        local,
                        prim: crate::ScenePrim {
                            local,
                            shape,
                            position: triple(line, "pos"),
                            rotation: quad(line, "rot"),
                            sensor: false,
                            phantom: false,
                            physical: true,
                            convex: false,
                            dynamics: Some(crate::PrimDynamics {
                                density: f32::from_bits(hex(line[field(line, "density")])),
                                gravity_modifier: 1.0,
                                buoyancy: 0.0,
                            }),
                            link_root: line[field(line, "link")].parse().expect("link"),
                            friction: 0.6,
                            restitution: f32::from_bits(hex(line[field(line, "restitution")])),
                        },
                    });
                }
                Some("state") => {
                    let beat: usize = line[1].parse().expect("beat");
                    beats[beat].push(Beat::State(State {
                        beat,
                        name: line[2].to_owned(),
                        local: line[3].parse().expect("local"),
                        body: line[5] == "1",
                        welded: line[7] == "1",
                        position: triple(line, "pos"),
                        rotation: quad(line, "rot"),
                        velocity: triple(line, "vel"),
                        angular: triple(line, "ang"),
                        mass: f32::from_bits(hex(line[field(line, "mass")])),
                        body_mass: f32::from_bits(hex(line[field(line, "bodymass")])),
                        center: triple(line, "com"),
                    }));
                }
                Some("counts") => {
                    let beat: usize = line[1].parse().expect("beat");
                    beats[beat].push(Beat::Count(Count {
                        bodies: line[field(line, "bodies")].parse().expect("bodies"),
                        shapes: line[field(line, "shapes")].parse().expect("shapes"),
                    }));
                }
                Some("link") => {
                    let beat: usize = line[1].parse().expect("beat");
                    beats[beat].push(Beat::Link {
                        child: line[2].parse().expect("child"),
                        root: line[3].parse().expect("root"),
                    });
                }
                Some("spin") => {
                    let beat: usize = line[1].parse().expect("beat");
                    beats[beat].push(Beat::Spin {
                        local: line[2].parse().expect("local"),
                        angular: [
                            f32::from_bits(hex(line[3])),
                            f32::from_bits(hex(line[4])),
                            f32::from_bits(hex(line[5])),
                        ],
                    });
                }
                Some("delink") => {
                    let beat: usize = line[1].parse().expect("beat");
                    beats[beat].push(Beat::Delink {
                        local: line[2].parse().expect("local"),
                    });
                }
                Some("carry") => {
                    let beat: usize = line[1].parse().expect("beat");
                    beats[beat].push(Beat::Carry {
                        rootvel: triple(line, "rootvel"),
                        roots: triple(line, "roots"),
                        offset: triple(line, "offset"),
                        partvel: triple(line, "partvel"),
                    });
                }
                _ => {}
            }
        }
        assert_eq!(placements.len(), 2);

        let root = placements[0].local;
        let child = placements[1].local;
        assert_ne!(root, child);

        let dt = 1.0 / HEARTBEAT_HZ as f32;
        let config = ferroan_config::Config::parse(
            "[Startup]\nphysics = Jolt\n[Jolt]\nPhysicsStepRate = 45\n",
        )
        .expect("config");
        let physics = crate::Physics::start_unbudgeted(&config, dt).expect("physics thread");
        physics
            .set_scene_terrain(&vec![terrain; REGION_METRES.pow(2)])
            .expect("terrain");
        // Setup places each part as its own root, as `AddPart` without a link
        // leaves it; the `link` line is what joins them.
        let placed: Vec<crate::ScenePrim> = placements.iter().map(|part| part.prim).collect();
        assert_eq!(
            physics.sync_scene_prims(Vec::new(), placed).expect("sync"),
            placements.len()
        );

        for (beat, events) in beats.iter().enumerate() {
            for event in events {
                match event {
                    Beat::State(recorded) => {
                        let Some(state) = physics.scene_prim_state(recorded.local).expect("read")
                        else {
                            wrong.push(format!(
                                "beat {} {}: local {} is not in the scene",
                                recorded.beat, recorded.name, recorded.local
                            ));
                            continue;
                        };
                        let label = format!("beat {} {}", recorded.beat, recorded.name);
                        if state.body != recorded.body {
                            wrong.push(format!(
                                "{label} body: got {} want {}",
                                state.body, recorded.body
                            ));
                        }
                        if state.welded != recorded.welded {
                            wrong.push(format!(
                                "{label} welded: got {} want {}",
                                state.welded, recorded.welded
                            ));
                        }
                        same!(format!("{label} pos"), state.position, recorded.position);
                        same!(format!("{label} rot"), state.rotation, recorded.rotation);
                        same!(format!("{label} vel"), state.velocity, recorded.velocity);
                        same!(format!("{label} ang"), state.angular, recorded.angular);
                        same!(format!("{label} mass"), [state.mass], [recorded.mass]);
                        same!(
                            format!("{label} bodymass"),
                            [state.body_mass],
                            [recorded.body_mass]
                        );
                        same!(
                            format!("{label} com"),
                            state.center_of_mass,
                            recorded.center
                        );
                    }
                    Beat::Count(recorded) => {
                        let counts = physics.scene_counts().expect("counts");
                        if counts.bodies != recorded.bodies || counts.shapes != recorded.shapes {
                            wrong.push(format!(
                                "beat {beat} counts: got bodies {} shapes {} want bodies {} shapes {}",
                                counts.bodies, counts.shapes, recorded.bodies, recorded.shapes
                            ));
                        }
                    }
                    Beat::Link { child, root } => {
                        if !physics.link_scene_prim(*child, *root).expect("link") {
                            wrong.push(format!("beat {beat}: the link was refused"));
                        }
                    }
                    Beat::Spin { local, angular } => {
                        if !physics
                            .set_scene_prim_angular(*local, *angular)
                            .expect("spin")
                        {
                            wrong.push(format!("beat {beat}: the spin was refused"));
                        }
                    }
                    Beat::Delink { local } => {
                        if !physics.delink_scene_prim(*local).expect("delink") {
                            wrong.push(format!("beat {beat}: the delink was refused"));
                        }
                    }
                    Beat::Carry {
                        rootvel,
                        roots,
                        offset,
                        partvel,
                    } => {
                        let label = format!("beat {beat} carry");
                        let Some(from_root) = physics.scene_prim_state(root).expect("read") else {
                            wrong.push(format!("{label}: the root is not in the scene"));
                            continue;
                        };
                        let Some(from_part) = physics.scene_prim_state(child).expect("read") else {
                            wrong.push(format!("{label}: the part is not in the scene"));
                            continue;
                        };
                        same!(format!("{label} rootvel"), from_root.velocity, *rootvel);
                        same!(format!("{label} roots"), from_root.angular, *roots);
                        let delta = [
                            from_part.position[0] - from_root.position[0],
                            from_part.position[1] - from_root.position[1],
                            from_part.position[2] - from_root.position[2],
                        ];
                        same!(format!("{label} offset"), delta, *offset);
                        same!(format!("{label} partvel"), from_part.velocity, *partvel);
                        // DelinkSpinTests.cs 60–65 on the numbers the Rust side
                        // read: it was spinning, and the part goes on somewhere
                        // other than at the root's own velocity. The recording's
                        // oracle holds the same rules, so a delink that proves
                        // nothing cannot be written down.
                        if roots[2] <= 1.0 {
                            wrong
                                .push(format!("{label}: the linkset was not spinning ({roots:?})"));
                        }
                        let alone = crate::vehicle_math::len_squared([
                            from_part.velocity[0] - rootvel[0],
                            from_part.velocity[1] - rootvel[1],
                            from_part.velocity[2] - rootvel[2],
                        ])
                        .sqrt();
                        if alone <= 1.0 {
                            wrong.push(format!(
                                "{label}: the part only took the root's linear velocity ({alone})"
                            ));
                        }
                    }
                }
            }
            physics.heartbeat(f64::from(dt)).expect("heartbeat");
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// The refusals the membership and spin entry points make, and what each
    /// one leaves behind: a local the scene does not hold, a part linked to
    /// itself, a part or a root the scene holds without dynamics, a child
    /// already welded, a part that is itself a linkset root, a delink of a part
    /// that is not a welded child, and a spin that is not a number.
    /// `JoltPrim.RotationalVelocity`'s setter refuses a value that is not a
    /// number and leaves the last one (1594–1605), and `link` and `delink` take
    /// nothing when the part they are given is not what they act on, so every
    /// part reads back exactly as it did before the call. The part the scene
    /// holds without dynamics is also the one place the readout of a part with
    /// no body record is pinned, against the mass the recording carries for the
    /// simulator's default density.
    #[test]
    fn a_refused_link_delink_or_spin_leaves_the_part_as_it_was() {
        let _hold = hold_jolt();
        let dt = 1.0 / HEARTBEAT_HZ as f32;
        let config = ferroan_config::Config::parse(
            "[Startup]\nphysics = Jolt\n[Jolt]\nPhysicsStepRate = 45\n",
        )
        .expect("config");
        let physics = crate::Physics::start_unbudgeted(&config, dt).expect("physics thread");
        physics.set_scene_terrain(&level_map(0.0)).expect("terrain");
        let dynamics = || crate::PrimDynamics {
            density: 1000.0,
            gravity_modifier: 1.0,
            buoyancy: 0.0,
        };
        let part = |local: u32, at: f32, dynamics: Option<crate::PrimDynamics>| crate::ScenePrim {
            local,
            shape: crate::ScenePrimShape::Analytic(crate::AnalyticShape::Box { half: [0.5; 3] }),
            position: [at, 128.0, 40.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            sensor: false,
            phantom: false,
            physical: dynamics.is_some(),
            convex: false,
            dynamics,
            link_root: local,
            friction: 0.6,
            restitution: 0.5,
        };
        assert_eq!(
            physics
                .sync_scene_prims(
                    Vec::new(),
                    vec![
                        part(500, 128.0, Some(dynamics())),
                        part(501, 130.0, Some(dynamics())),
                        part(502, 132.0, None),
                        part(503, 134.0, Some(dynamics())),
                    ],
                )
                .expect("sync"),
            4
        );
        let read = |local: u32| physics.scene_prim_state(local).expect("read");
        let before = (read(500), read(501), read(502));
        // A part the scene holds without dynamics still has a static body, and
        // reads the mass the recording pins for the simulator's default density:
        // `linkset.txt` 11 carries density `447A0000` (1000) and mass
        // `41200000` (10) for a one-metre cube, and `JoltPrim.PhysicalDensity`
        // (1311) scales the default by `DensityScaleFactor`. Its body record was
        // never given a mass, so `BodyMass` reads 0 and `Mass` is its own.
        let still = read(502).expect("the part is in the scene");
        assert!(still.body && !still.welded, "{still:?}");
        assert!((still.mass - 10.0).abs() < 1e-3, "{still:?}");
        assert_eq!(still.body_mass, 0.0, "{still:?}");

        // A self-link, a part and a root the scene does not hold, and a part
        // or a root the scene holds without dynamics.
        assert!(!physics.link_scene_prim(500, 500).expect("link"));
        assert!(!physics.link_scene_prim(999, 500).expect("link"));
        assert!(!physics.link_scene_prim(501, 999).expect("link"));
        assert!(!physics.link_scene_prim(502, 500).expect("link"));
        assert!(!physics.link_scene_prim(501, 502).expect("link"));
        // A delink of a part that is not a welded child, and of a local the
        // scene does not hold.
        assert!(!physics.delink_scene_prim(500).expect("delink"));
        assert!(!physics.delink_scene_prim(999).expect("delink"));
        // A spin that is not a number, and a local the scene does not hold.
        assert!(
            !physics
                .set_scene_prim_angular(500, [f32::NAN, 0.0, 0.0])
                .expect("spin")
        );
        assert!(
            !physics
                .set_scene_prim_angular(999, [0.0, 0.0, 1.0])
                .expect("spin")
        );
        assert_eq!((read(500), read(501), read(502)), before);

        // The real link, taken twice before the drain as `LinkChild` takes it:
        // the child keeps the body it has until the drain welds it.
        assert!(physics.link_scene_prim(501, 500).expect("link"));
        assert!(physics.link_scene_prim(501, 500).expect("link"));
        assert!(read(501).expect("the part is in the scene").body);
        physics.heartbeat(f64::from(dt)).expect("heartbeat");
        let state = read(501).expect("the part is in the scene");
        assert!(state.welded && !state.body, "the drain did not weld it");
        // The same link on a child the root has welded is refused, and nothing
        // moves: there is no body left to weld.
        let welded = read(501);
        assert!(!physics.link_scene_prim(501, 500).expect("link"));
        assert_eq!(read(501), welded);
        // A part that is itself the root of a linkset of its own is refused, and
        // the scene is left exactly as it was: neither part reads differently and
        // the two live counts do not move. Pin9 takes this link and orphans the
        // root's compound and its children, because `RebuildCompoundNow` puts the
        // child's own shape in the new compound (2094–2118) — the row's one
        // deviation from the pin, recorded in docs/found/Q142.md.
        let counts = physics.scene_counts().expect("counts");
        let roots = (read(500), read(501));
        assert!(!physics.link_scene_prim(500, 503).expect("link"));
        assert_eq!((read(500), read(501)), roots);
        assert_eq!(physics.scene_counts().expect("counts"), counts);
        // A spin that is not a number leaves a welded child's last one, and a
        // real one reaches it.
        assert!(
            !physics
                .set_scene_prim_angular(501, [f32::NAN, 0.0, 0.0])
                .expect("spin")
        );
        assert_eq!(
            read(501).expect("the part is in the scene").angular,
            [0.0; 3]
        );
        assert!(
            physics
                .set_scene_prim_angular(501, [0.0, 0.0, 2.0])
                .expect("spin")
        );
        assert_eq!(
            read(501).expect("the part is in the scene").angular,
            [0.0, 0.0, 2.0]
        );
    }

    /// A delink the body table will not admit: the part stays welded to its
    /// root, the centre still reads as the two parts' weighted one, the two
    /// live counts do not move, and the refusal is reported through
    /// `physics.scene-bodies` as placement and the stock boxes report it
    /// ([docs/LIMITS.md](../../../docs/LIMITS.md)). Pin9 would leave the part
    /// body-less with no root; the refusal keeps a state the engine can still
    /// read, and is the one place this row deviates from it.
    #[test]
    fn a_delink_past_the_body_table_leaves_the_part_welded() {
        let _hold = hold_jolt();
        let _refusals = crate::terrain::test_refusal_lock();
        let dt = 1.0 / HEARTBEAT_HZ as f32;
        // Four bodies: the terrain's slot and three.
        let config = ferroan_config::Config::parse(
            "[Startup]\nphysics = Jolt\n[Jolt]\nPhysicsStepRate = 45\nMaxBodies = 4\n",
        )
        .expect("config");
        let physics = crate::Physics::start_unbudgeted(&config, dt).expect("physics thread");
        physics.set_scene_terrain(&level_map(0.0)).expect("terrain");
        let part = |local: u32, at: f32| crate::ScenePrim {
            local,
            shape: crate::ScenePrimShape::Analytic(crate::AnalyticShape::Box { half: [0.5; 3] }),
            position: [at, 128.0, 40.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            sensor: false,
            phantom: false,
            physical: true,
            convex: false,
            dynamics: Some(crate::PrimDynamics {
                density: 1000.0,
                gravity_modifier: 1.0,
                buoyancy: 0.0,
            }),
            link_root: local,
            friction: 0.6,
            restitution: 0.5,
        };
        assert_eq!(
            physics
                .sync_scene_prims(Vec::new(), vec![part(600, 128.0), part(601, 130.0)])
                .expect("sync"),
            2
        );
        assert!(physics.link_scene_prim(601, 600).expect("link"));
        physics.heartbeat(f64::from(dt)).expect("heartbeat");
        // The weld released the child's body, so fill the table back up until
        // the scene refuses the next box.
        let mut filled = 0;
        for index in 0..4 {
            let placed = physics
                .add_scene_box(
                    [0.5; 3],
                    [200.0 + 2.0 * index as f32, 200.0, 40.0],
                    false,
                    1.0,
                )
                .is_ok();
            if !placed {
                break;
            }
            filled += 1;
        }
        assert!(filled > 0, "the table was not filled");
        // Filling the table reported its own refusal. The delink below must
        // report one more and nothing else.
        let before = crate::terrain::test_refusals(ferroan_diag::PHYSICS_SCENE_BODIES);
        let counts = physics.scene_counts().expect("counts");
        // Ten kilograms each, two metres apart: the centre is one metre east
        // of the root's origin while the child is in the list the centre is
        // computed from.
        let root = physics.scene_prim_state(600).expect("read").expect("held");
        assert!((root.center_of_mass[0] - 129.0).abs() < 1e-3, "{root:?}");

        assert!(!physics.delink_scene_prim(601).expect("delink"));
        let child = physics.scene_prim_state(601).expect("read").expect("held");
        assert!(child.welded && !child.body, "the part left the linkset");
        let after = physics.scene_prim_state(600).expect("read").expect("held");
        assert!((after.center_of_mass[0] - 129.0).abs() < 1e-3, "{after:?}");
        assert_eq!(physics.scene_counts().expect("counts"), counts);
        assert_eq!(
            crate::terrain::test_refusals(ferroan_diag::PHYSICS_SCENE_BODIES) - before,
            1
        );
    }

    /// A part a frame places into a linkset the scene already holds.
    /// `SceneObjectPart.AddToPhysics` links a physical child's new actor to its
    /// root's (`SceneObjectPart.cs` 5123–5133) and the root then waits for
    /// `DrainDirtyLinksets` (`JoltScene.cs` 2743–2746), so the part is still a
    /// part with a body of its own until the next heartbeat. The recording shows
    /// the same deferral through the `link` command — its beat 1 reads
    /// `body 1 welded 0` for both parts at `shapes 3`, and only beat 2 reads
    /// `body 0 welded 1`, `bodymass` 10.0 → 15.0, `com` x → 129.0 and
    /// `shapes 4` — but it places both parts unlinked (`linkset.txt` 11–12 each
    /// carry their own local), so the placement path is this test's.
    #[test]
    fn a_part_placed_into_a_linkset_waits_for_the_drain() {
        let _hold = hold_jolt();
        let dt = 1.0 / HEARTBEAT_HZ as f32;
        let config = ferroan_config::Config::parse(
            "[Startup]\nphysics = Jolt\n[Jolt]\nPhysicsStepRate = 45\nMaxBodies = 64\n",
        )
        .expect("config");
        let physics = crate::Physics::start_unbudgeted(&config, dt).expect("physics thread");
        physics.set_scene_terrain(&level_map(0.0)).expect("terrain");
        let part = |local: u32, at: f32, root: u32, density: f32| crate::ScenePrim {
            local,
            shape: crate::ScenePrimShape::Analytic(crate::AnalyticShape::Box { half: [0.5; 3] }),
            position: [at, 128.0, 40.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            sensor: false,
            phantom: false,
            physical: true,
            convex: false,
            dynamics: Some(crate::PrimDynamics {
                density,
                gravity_modifier: 1.0,
                buoyancy: 0.0,
            }),
            link_root: root,
            friction: 0.6,
            restitution: 0.5,
        };
        // The recording's two densities: a one-metre cube at 1000 is 10 kg and
        // one at 500 is 5 kg, two metres apart in the recording's arrangement.
        assert_eq!(
            physics
                .sync_scene_prims(
                    Vec::new(),
                    vec![part(700, 128.0, 700, 1000.0), part(701, 130.0, 700, 500.0)]
                )
                .expect("sync"),
            2
        );
        // Before the drain the new part still has a body of its own and the root
        // is not yet a compound: its mass is its own and its centre is its own
        // origin, not the two parts' weighted one.
        let before = physics.scene_counts().expect("counts");
        let child = physics.scene_prim_state(701).expect("read").expect("held");
        assert!(child.body && !child.welded, "{child:?}");
        let root = physics.scene_prim_state(700).expect("read").expect("held");
        assert!((root.body_mass - 10.0).abs() < 1e-3, "{root:?}");
        assert!((root.center_of_mass[0] - 128.0).abs() < 1e-3, "{root:?}");

        physics.heartbeat(f64::from(dt)).expect("heartbeat");

        // The drain welded it: the child's body is released and the compound is
        // one more registered shape, as the recording's beats 1 and 2 read.
        let after = physics.scene_counts().expect("counts");
        assert_eq!(
            (after.bodies, after.shapes),
            (before.bodies - 1, before.shapes + 1),
            "{before:?} then {after:?}"
        );
        let child = physics.scene_prim_state(701).expect("read").expect("held");
        assert!(!child.body && child.welded, "{child:?}");
        let root = physics.scene_prim_state(700).expect("read").expect("held");
        // Fifteen kilograms for the linkset, and its centre the mass-weighted
        // one: (10 × 128 + 5 × 130) / 15.
        assert!((root.body_mass - 15.0).abs() < 1e-3, "{root:?}");
        assert!(
            (root.center_of_mass[0] - (1280.0 + 650.0) / 15.0).abs() < 1e-3,
            "{root:?}"
        );
    }

    /// The drain-time re-check of the nested-root refusal: `link_prim` sees a
    /// part at link time only, and the weld waits for the drain, so one beat
    /// can link a child into a root and the root into another root. Both
    /// calls are taken, because the root has no compound and no children
    /// until its own drain runs. The drain welds the child into its root
    /// first, then meets the root holding a compound at the other root's
    /// rebuild and leaves it: the root stays the root of its own linkset,
    /// the child stays readable through it, and the counts add up. Welding
    /// the root instead would destroy its compound, drop the child's shape
    /// without a destroy, and leave `linked_to` naming a local that has left
    /// `prims` — the state the refusal exists to prevent, which
    /// `a_refused_link_delink_or_spin_leaves_the_part_as_it_was` covers at
    /// link time and this test covers at the drain.
    #[test]
    fn a_root_welded_in_the_same_beat_stays_a_root_with_its_child() {
        let _hold = hold_jolt();
        let dt = 1.0 / HEARTBEAT_HZ as f32;
        let config = ferroan_config::Config::parse(
            "[Startup]\nphysics = Jolt\n[Jolt]\nPhysicsStepRate = 45\nMaxBodies = 64\n",
        )
        .expect("config");
        let physics = crate::Physics::start_unbudgeted(&config, dt).expect("physics thread");
        physics.set_scene_terrain(&level_map(0.0)).expect("terrain");
        let part = |local: u32, at: f32, density: f32| crate::ScenePrim {
            local,
            shape: crate::ScenePrimShape::Analytic(crate::AnalyticShape::Box { half: [0.5; 3] }),
            position: [at, 128.0, 40.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            sensor: false,
            phantom: false,
            physical: true,
            convex: false,
            dynamics: Some(crate::PrimDynamics {
                density,
                gravity_modifier: 1.0,
                buoyancy: 0.0,
            }),
            link_root: local,
            friction: 0.6,
            restitution: 0.5,
        };
        // The recording's two densities: a one-metre cube at 1000 is 10 kg and
        // one at 500 is 5 kg.
        assert_eq!(
            physics
                .sync_scene_prims(
                    Vec::new(),
                    vec![
                        part(800, 128.0, 1000.0),
                        part(801, 130.0, 500.0),
                        part(802, 132.0, 1000.0)
                    ],
                )
                .expect("sync"),
            3
        );
        let counts = physics.scene_counts().expect("counts");
        // One beat, two links: the child into the root, then the root into
        // another root. Both are taken at link time.
        assert!(physics.link_scene_prim(801, 800).expect("link"));
        assert!(physics.link_scene_prim(800, 802).expect("link"));
        physics.heartbeat(f64::from(dt)).expect("heartbeat");
        // The drain welded 801 into 800 first, then skipped 800 at 802's
        // rebuild: it holds a compound, so it stays the root of its own
        // linkset and 802 stays a part with a body of its own.
        let child = physics
            .scene_prim_state(801)
            .expect("read")
            .expect("the child is readable");
        assert!(!child.body && child.welded, "{child:?}");
        let root = physics
            .scene_prim_state(800)
            .expect("read")
            .expect("the root is readable");
        assert!(root.body && !root.welded, "{root:?}");
        assert!((root.body_mass - 15.0).abs() < 1e-3, "{root:?}");
        // The root's centre is its linkset's weighted one — (10 × 128 + 5 ×
        // 130) / 15 — which also pins the reset: a root left naming 802 as
        // its link root would read its own centre instead.
        assert!(
            (root.center_of_mass[0] - (1280.0 + 650.0) / 15.0).abs() < 1e-3,
            "{root:?}"
        );
        let other = physics
            .scene_prim_state(802)
            .expect("read")
            .expect("the other root is readable");
        assert!(other.body && !other.welded, "{other:?}");
        assert!((other.body_mass - 10.0).abs() < 1e-3, "{other:?}");
        // The counts add up: the child's body is gone and the compound is one
        // more shape, and every part is still in them.
        let after = physics.scene_counts().expect("counts");
        assert_eq!(
            (after.bodies, after.shapes),
            (counts.bodies - 1, counts.shapes + 1),
            "{counts:?} then {after:?}"
        );
    }

    /// The other ways a marked part's state changes before the drain, each of
    /// which the drain-time re-check leaves as its own body: a child re-linked
    /// to another root in the same beat (where the root marked first used to
    /// win), a part `sync_prims` replaces after its `link_prim` and before the
    /// drain with an entry naming itself, and a child whose root is itself
    /// welded into another root first in the same beat (where the root leaves
    /// `prims` before the child's rebuild runs and the child's `link_root`
    /// would keep naming it). The third also pins the reset the absent root's
    /// drain makes: the child is refused a delink once the beat is over,
    /// because it is neither welded nor pending.
    #[test]
    fn a_relinked_or_replaced_child_is_left_as_its_own_body() {
        let _hold = hold_jolt();
        let dt = 1.0 / HEARTBEAT_HZ as f32;
        let config = ferroan_config::Config::parse(
            "[Startup]\nphysics = Jolt\n[Jolt]\nPhysicsStepRate = 45\nMaxBodies = 64\n",
        )
        .expect("config");
        let physics = crate::Physics::start_unbudgeted(&config, dt).expect("physics thread");
        physics.set_scene_terrain(&level_map(0.0)).expect("terrain");
        let part = |local: u32, at: f32, root: u32| crate::ScenePrim {
            local,
            shape: crate::ScenePrimShape::Analytic(crate::AnalyticShape::Box { half: [0.5; 3] }),
            position: [at, 128.0, 40.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            sensor: false,
            phantom: false,
            physical: true,
            convex: false,
            dynamics: Some(crate::PrimDynamics {
                density: 1000.0,
                gravity_modifier: 1.0,
                buoyancy: 0.0,
            }),
            link_root: root,
            friction: 0.6,
            restitution: 0.5,
        };
        let read = |local: u32| {
            physics
                .scene_prim_state(local)
                .expect("read")
                .expect("the part is in the scene")
        };

        // A child re-linked to another root before the drain: the last call
        // named 812, but neither root takes the part — each rebuild skips it
        // and the reset leaves it naming itself, so it keeps the body it has.
        assert_eq!(
            physics
                .sync_scene_prims(
                    Vec::new(),
                    vec![
                        part(810, 128.0, 810),
                        part(811, 130.0, 811),
                        part(812, 132.0, 812)
                    ],
                )
                .expect("sync"),
            3
        );
        let counts = physics.scene_counts().expect("counts");
        assert!(physics.link_scene_prim(811, 810).expect("link"));
        assert!(physics.link_scene_prim(811, 812).expect("link"));
        physics.heartbeat(f64::from(dt)).expect("heartbeat");
        let relinked = read(811);
        assert!(relinked.body && !relinked.welded, "{relinked:?}");
        assert!((relinked.body_mass - 10.0).abs() < 1e-3, "{relinked:?}");
        assert!(read(810).body && !read(810).welded);
        assert!(read(812).body && !read(812).welded);
        assert_eq!(physics.scene_counts().expect("counts"), counts);

        // A part `sync_prims` replaces after its link and before the drain:
        // the replacement entry names itself, so the root's rebuild skips it
        // and the part keeps the new body the replacement placed.
        assert_eq!(
            physics
                .sync_scene_prims(
                    Vec::new(),
                    vec![part(820, 128.0, 820), part(821, 130.0, 821)],
                )
                .expect("sync"),
            2
        );
        assert!(physics.link_scene_prim(821, 820).expect("link"));
        let counts = physics.scene_counts().expect("counts");
        assert_eq!(
            physics
                .sync_scene_prims(Vec::new(), vec![part(821, 131.0, 821)])
                .expect("sync"),
            1
        );
        physics.heartbeat(f64::from(dt)).expect("heartbeat");
        let replaced = read(821);
        assert!(replaced.body && !replaced.welded, "{replaced:?}");
        assert!((replaced.position[0] - 131.0).abs() < 0.5, "{replaced:?}");
        assert_eq!(physics.scene_counts().expect("counts"), counts);

        // A child whose root is itself welded into another root first in the
        // same beat: the root leaves `prims` before the child's rebuild runs,
        // and the absent root's drain leaves the child naming itself, so the
        // child is refused a delink once the beat is over.
        assert_eq!(
            physics
                .sync_scene_prims(
                    Vec::new(),
                    vec![
                        part(830, 128.0, 830),
                        part(831, 130.0, 831),
                        part(832, 132.0, 832)
                    ],
                )
                .expect("sync"),
            3
        );
        let counts = physics.scene_counts().expect("counts");
        assert!(physics.link_scene_prim(830, 831).expect("link"));
        assert!(physics.link_scene_prim(832, 830).expect("link"));
        physics.heartbeat(f64::from(dt)).expect("heartbeat");
        let orphan = read(832);
        assert!(orphan.body && !orphan.welded, "{orphan:?}");
        assert!(!physics.delink_scene_prim(832).expect("delink"));
        // The root 830 was welded into 831, and 832 is beside them with a
        // body of its own: one body released, one compound more.
        let after = physics.scene_counts().expect("counts");
        assert_eq!(
            (after.bodies, after.shapes),
            (counts.bodies - 1, counts.shapes + 1),
            "{counts:?} then {after:?}"
        );
    }

    /// The delink between the `link` and the drain cancels it, as Pin9's
    /// `delink` cancels a part with `_linkRoot != null && !_welded`
    /// (`JoltPrim.cs` 2003–2016): `_linkRoot` is cleared, `UnlinkChild` takes
    /// the part off `_linkChildren` and marks the root again (2044–2055), and
    /// the part keeps the body, pose and velocity it has. The root stays
    /// marked, so the next drain rebuilds it without the part, and the part
    /// goes on with its own body. Where the drain had nothing to cancel, the
    /// pending weld list would have welded the part anyway.
    #[test]
    fn a_delink_before_the_drain_cancels_the_link() {
        let _hold = hold_jolt();
        let dt = 1.0 / HEARTBEAT_HZ as f32;
        let config = ferroan_config::Config::parse(
            "[Startup]\nphysics = Jolt\n[Jolt]\nPhysicsStepRate = 45\nMaxBodies = 64\n",
        )
        .expect("config");
        let physics = crate::Physics::start_unbudgeted(&config, dt).expect("physics thread");
        physics.set_scene_terrain(&level_map(0.0)).expect("terrain");
        let part = |local: u32, at: f32| crate::ScenePrim {
            local,
            shape: crate::ScenePrimShape::Analytic(crate::AnalyticShape::Box { half: [0.5; 3] }),
            position: [at, 128.0, 40.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            sensor: false,
            phantom: false,
            physical: true,
            convex: false,
            dynamics: Some(crate::PrimDynamics {
                density: 1000.0,
                gravity_modifier: 1.0,
                buoyancy: 0.0,
            }),
            link_root: local,
            friction: 0.6,
            restitution: 0.5,
        };
        assert_eq!(
            physics
                .sync_scene_prims(Vec::new(), vec![part(840, 128.0), part(841, 130.0)])
                .expect("sync"),
            2
        );
        let counts = physics.scene_counts().expect("counts");
        let read = |local: u32| {
            physics
                .scene_prim_state(local)
                .expect("read")
                .expect("the part is in the scene")
        };
        let before = (read(840), read(841));
        assert!(physics.link_scene_prim(841, 840).expect("link"));
        // The delink lands between the link and the drain.
        assert!(physics.delink_scene_prim(841).expect("delink"));
        // Nothing moved: the part keeps the body it has and the root is not
        // welded, exactly as before the link.
        assert_eq!((read(840), read(841)), before);
        physics.heartbeat(f64::from(dt)).expect("heartbeat");
        // The root stayed marked, so its rebuild ran — with no child to weld,
        // it is the lone body it always was.
        let child = read(841);
        assert!(child.body && !child.welded, "{child:?}");
        assert!((child.body_mass - 10.0).abs() < 1e-3, "{child:?}");
        let root = read(840);
        assert!(root.body && !root.welded, "{root:?}");
        assert!((root.body_mass - 10.0).abs() < 1e-3, "{root:?}");
        assert_eq!(physics.scene_counts().expect("counts"), counts);
    }

    /// Q191 (P3.71): the hole a physical prim of shape type PRIM keeps. The
    /// recording places four one-metre prims at z = 40 over flat 25 m terrain,
    /// buoyancy 1, so each holds its place: a cut box (ProfileBegin 9375) and
    /// a hollow box (ProfileHollow 25000) as cells, and the same two as convex
    /// hulls. The harness casts its rays once the first step has run, on the
    /// Static | Dynamic filter with the terrain out, over a span of three.
    ///
    /// A ray down a hollow box's middle misses on the cells and hits on the
    /// hull, and a ray down a cut box's notch misses on the cells and hits on
    /// the hull: the holes stay open, and a single outer hull is a failed
    /// match for this default-type prim. Every hit is compared bit for bit —
    /// the body handle included, terrain first and the prims in placement
    /// order as the harness's handle table gives them — so the sides'
    /// last-ulp differences between the cell compounds and the one hulls are
    /// the recording's, not approximated.
    #[test]
    fn the_recorded_hole_stays_open_and_the_rays_match() {
        let _hold = hold_jolt();
        let recording = include_str!("../../../fixtures/jolt-record/prim-cells.txt");
        let terrain =
            f32::from_bits(u32::from_str_radix(fixture_word(recording, "terrain"), 16).unwrap());
        let filter: u32 = fixture_word(recording, "filter").parse().unwrap();
        assert_eq!(filter, QUERY_STATIC | QUERY_DYNAMIC);
        let config = ferroan_config::Config::parse(
            "[Startup]\nphysics = Jolt\n[Jolt]\nPhysicsStepRate = 0\n",
        )
        .expect("config");
        let physics = crate::Physics::start_unbudgeted(&config, 1.0 / 11.0).expect("thread");
        physics
            .set_scene_terrain(&level_map(terrain))
            .expect("terrain");

        struct RecordedHit {
            body: u32,
            user_data: u64,
            child_user_data: u32,
            distance_bits: u32,
            point: [u32; 3],
            normal: [u32; 3],
        }
        struct RecordedRay {
            name: String,
            origin: [f32; 3],
            direction: [f32; 3],
            length: f32,
            limit: usize,
            want: usize,
            /// Set when the recording answers the ray with a `span` line; a
            /// ray without one would cast at limit 0 and pass vacuously.
            span: bool,
            hits: Vec<RecordedHit>,
        }
        let hex = |text: &str| u32::from_str_radix(text, 16).expect("bits");
        let mut prims: Vec<ScenePrim> = Vec::new();
        let mut rays: Vec<RecordedRay> = Vec::new();
        for line in recording.lines() {
            if let Some(rest) = line.strip_prefix("shape ") {
                let tokens: Vec<&str> = rest.split_whitespace().collect();
                let at = |name: &str| tokens.iter().position(|w| *w == name).expect(name) + 1;
                let u8_at = |name: &str| tokens[at(name)].parse::<u8>().expect(name);
                let u16_at = |name: &str| tokens[at(name)].parse::<u16>().expect(name);
                let triple = |name: &str| {
                    [
                        f32::from_bits(hex(tokens[at(name)])),
                        f32::from_bits(hex(tokens[at(name) + 1])),
                        f32::from_bits(hex(tokens[at(name) + 2])),
                    ]
                };
                let real = |name: &str| f32::from_bits(hex(tokens[at(name)]));
                let local: u32 = tokens[0].parse().expect("local");
                assert_eq!(tokens[at("physical")], "1", "{local} is physical");
                assert_eq!(tokens[at("buoyancy")], "1", "{local} holds its place");
                prims.push(ScenePrim {
                    local,
                    shape: ScenePrimShape::Profile(ProfilePrim {
                        profile_begin: u16_at("begin"),
                        profile_end: u16_at("end"),
                        path_begin: 0,
                        path_end: 0,
                        profile_curve: u8_at("profile"),
                        path_curve: u8_at("path"),
                        profile_hollow: u16_at("hollow"),
                        path_scale_x: u8_at("scale"),
                        path_scale_y: tokens[at("scale") + 1].parse().expect("scale y"),
                        path_shear_x: 0,
                        path_shear_y: 0,
                        path_twist: 0,
                        path_twist_begin: 0,
                        path_taper_x: 0,
                        path_taper_y: 0,
                        path_skew: 0,
                        path_radius_offset: 0,
                        path_revolutions: 0,
                        size: triple("size"),
                    }),
                    position: triple("pos"),
                    rotation: [
                        f32::from_bits(hex(tokens[at("rot")])),
                        f32::from_bits(hex(tokens[at("rot") + 1])),
                        f32::from_bits(hex(tokens[at("rot") + 2])),
                        f32::from_bits(hex(tokens[at("rot") + 3])),
                    ],
                    sensor: false,
                    phantom: false,
                    physical: true,
                    convex: tokens[at("convex")] == "1",
                    // The material and rotation the recording read back from
                    // the harness's own actor after its add (`JoltPrim.cs`
                    // 1292, 1382, 1392, 1436; the Orientation property at
                    // 1066); buoyancy 1 is asserted above.
                    dynamics: Some(PrimDynamics {
                        density: real("density"),
                        gravity_modifier: real("gravity"),
                        buoyancy: 1.0,
                    }),
                    link_root: local,
                    friction: real("friction"),
                    restitution: real("restitution"),
                });
            } else if let Some(rest) = line.strip_prefix("ray ") {
                let tokens: Vec<&str> = rest.split_whitespace().collect();
                let triple = |at: usize| {
                    [
                        f32::from_bits(hex(tokens[at])),
                        f32::from_bits(hex(tokens[at + 1])),
                        f32::from_bits(hex(tokens[at + 2])),
                    ]
                };
                // ray <name> origin <3 words> dir <3 words> len <word>
                rays.push(RecordedRay {
                    name: tokens[0].to_owned(),
                    origin: triple(2),
                    direction: triple(6),
                    length: f32::from_bits(hex(tokens[10])),
                    limit: 0,
                    want: 0,
                    span: false,
                    hits: Vec::new(),
                });
            } else if let Some(rest) = line.strip_prefix("span ") {
                let tokens: Vec<&str> = rest.split_whitespace().collect();
                let ray = rays.last_mut().expect("a span follows its ray");
                ray.limit = tokens[0].parse().expect("span limit");
                ray.want = tokens[1].parse().expect("span count");
                ray.span = true;
            } else if let Some(rest) = line.strip_prefix("hit ") {
                let tokens: Vec<&str> = rest.split_whitespace().collect();
                let ray = rays.last_mut().expect("a hit follows its ray");
                ray.hits.push(RecordedHit {
                    body: tokens[0].parse().expect("body"),
                    user_data: tokens[1].parse().expect("user data"),
                    child_user_data: tokens[2].parse().expect("child user data"),
                    distance_bits: hex(tokens[3]),
                    point: [hex(tokens[4]), hex(tokens[5]), hex(tokens[6])],
                    normal: [hex(tokens[7]), hex(tokens[8]), hex(tokens[9])],
                });
            }
        }
        assert_eq!(prims.len(), 4, "the recording has four prims");
        assert_eq!(rays.len(), 30, "the recording has thirty rays");
        for ray in &rays {
            assert!(ray.span, "{}: the recording carries a span line", ray.name);
            assert_eq!(ray.hits.len(), ray.want, "{}", ray.name);
        }
        assert_eq!(
            physics.sync_scene_prims(Vec::new(), prims).expect("sync"),
            4
        );
        // The harness casts once the first step has run; buoyancy 1 leaves
        // every body where it was placed.
        physics.heartbeat(1.0 / 11.0).expect("heartbeat");
        for ray in &rays {
            let hits = physics
                .scene_rays(ray.origin, ray.direction, ray.length, filter, ray.limit)
                .expect("rays");
            assert_eq!(hits.len(), ray.want, "{}: span", ray.name);
            for (hit, want) in hits.iter().zip(&ray.hits) {
                assert_eq!(hit.body, want.body, "{}: body handle", ray.name);
                assert_eq!(hit.user_data, want.user_data, "{}: user data", ray.name);
                assert_eq!(
                    hit.child_user_data, want.child_user_data,
                    "{}: child user data",
                    ray.name
                );
                assert_eq!(
                    hit.distance.to_bits(),
                    want.distance_bits,
                    "{}: distance",
                    ray.name
                );
                assert_eq!(
                    hit.point.map(f32::to_bits),
                    want.point,
                    "{}: point",
                    ray.name
                );
                assert_eq!(
                    hit.normal.map(f32::to_bits),
                    want.normal,
                    "{}: normal",
                    ray.name
                );
            }
        }
    }

    /// One ray of the resize recording: what it was cast as and what it
    /// answered.
    #[derive(Clone)]
    struct ResizeRay {
        name: String,
        origin: [f32; 3],
        direction: [f32; 3],
        length: f32,
        limit: usize,
        want: usize,
        hits: Vec<ResizeHit>,
    }

    /// One answer of a resize ray, in the bits the recording wrote. The body and
    /// the two user data words are the ids and the parent this channel names
    /// exact; the distance, the point and the normal are the cast's.
    #[derive(Clone, Copy)]
    struct ResizeHit {
        body: u32,
        user_data: u64,
        child_user_data: u32,
        distance_bits: u32,
        point: [u32; 3],
        normal: [u32; 3],
    }

    /// One part of one case at one phase: the handle, the cook and the pose the
    /// harness read back from the actor and the backend.
    #[derive(Default)]
    struct ResizeRead {
        handle: u32,
        size: [f32; 3],
        pos: [f32; 3],
        vel: [f32; 3],
        hulls: u32,
        volume_bits: u64,
        factor_bits: u32,
        cost_bits: u32,
        mass_bits: u32,
        kind: String,
    }

    /// What one case touched at one phase, as the actor's collision updates
    /// derived them: the land, and the colliders' local ids.
    #[derive(Default)]
    struct ResizeTouch {
        land: bool,
        ids: Vec<u32>,
    }

    /// The resize recording walked into the parts each case places, one read per
    /// (case, phase, part), one touch per (case, phase), the rays per
    /// (case, phase, ray) and the collision events the watch logged.
    struct ResizeFixture {
        parts: Vec<(String, String, ScenePrim)>,
        reads: Vec<((String, String, String), ResizeRead)>,
        touches: Vec<((String, String), ResizeTouch)>,
        rays: Vec<((String, String, String), ResizeRay)>,
        events: Vec<(String, String)>,
    }

    impl ResizeFixture {
        /// The read a (case, phase, part) names, starting a new one when the
        /// recording has not met it.
        fn read(&mut self, case: &str, phase: &str, which: &str) -> &mut ResizeRead {
            let key = (case.to_owned(), phase.to_owned(), which.to_owned());
            let index = match self
                .reads
                .iter()
                .position(|(found, _)| found.0 == key.0 && found.1 == key.1 && found.2 == key.2)
            {
                Some(index) => index,
                None => {
                    self.reads.push((key, ResizeRead::default()));
                    self.reads.len() - 1
                }
            };
            &mut self.reads[index].1
        }

        /// What a case touched at a phase, starting a new read when the
        /// recording has not met it.
        fn touch(&mut self, case: &str, phase: &str) -> &mut ResizeTouch {
            let key = (case.to_owned(), phase.to_owned());
            let index = match self
                .touches
                .iter()
                .position(|(found, _)| found.0 == key.0 && found.1 == key.1)
            {
                Some(index) => index,
                None => {
                    self.touches.push((key, ResizeTouch::default()));
                    self.touches.len() - 1
                }
            };
            &mut self.touches[index].1
        }

        /// The read a (case, phase, part) names, when the recording has it.
        fn find(&self, case: &str, phase: &str, which: &str) -> Option<&ResizeRead> {
            self.reads
                .iter()
                .find(|((c, p, w), _)| {
                    c.as_str() == case && p.as_str() == phase && w.as_str() == which
                })
                .map(|(_, read)| read)
        }

        /// What a case touched at a phase, when the recording has it.
        fn found_touch(&self, case: &str, phase: &str) -> Option<&ResizeTouch> {
            self.touches
                .iter()
                .find(|((c, p), _)| c.as_str() == case && p.as_str() == phase)
                .map(|(_, touch)| touch)
        }

        /// The part a case places as `which`: `hollow` and `root` as placed,
        /// `resize` as read back after the size change and `reshape` as read
        /// back after the shape change.
        fn part(&self, case: &str, which: &str) -> Option<ScenePrim> {
            self.parts
                .iter()
                .find(|(c, w, _)| c.as_str() == case && w.as_str() == which)
                .map(|(_, _, prim)| *prim)
        }

        /// The parts a case places, in the order the harness gave them and
        /// without the changes: `resize` and `reshape` for the first three
        /// cases, `reshape` and `boxback` for the cylinder case's two.
        fn placed(&self, case: &str) -> Vec<ScenePrim> {
            self.parts
                .iter()
                .filter(|(c, w, _)| {
                    c.as_str() == case && !["resize", "reshape", "boxback"].contains(&w.as_str())
                })
                .map(|(_, _, prim)| *prim)
                .collect()
        }

        /// The rays a case cast at a phase, in the order the recording wrote
        /// them.
        fn rays(&self, case: &str, phase: &str) -> Vec<&ResizeRay> {
            self.rays
                .iter()
                .filter(|((c, p, _), _)| c.as_str() == case && p.as_str() == phase)
                .map(|(_, ray)| ray)
                .collect()
        }
    }

    /// Walk the resize recording. The `part` lines are the inputs, in the order
    /// the harness gave them; the `state`, `cook`, `touch` and `capacity` lines
    /// are what it read back; the `ray`, `span` and `hit` lines are the casts;
    /// and the `watch` lines are the collision events the actor raised.
    fn resize_fixture(recording: &str) -> ResizeFixture {
        let hex = |text: &str| u32::from_str_radix(text, 16).expect("bits");
        let mut fixture = ResizeFixture {
            parts: Vec::new(),
            reads: Vec::new(),
            touches: Vec::new(),
            rays: Vec::new(),
            events: Vec::new(),
        };
        let mut current: Option<usize> = None;
        for line in recording.lines() {
            let words: Vec<&str> = line.split_whitespace().collect();
            if words.is_empty() {
                continue;
            }
            let at = |name: &str| words.iter().position(|w| *w == name).expect(name) + 1;
            let real = |name: &str| f32::from_bits(hex(words[at(name)]));
            let triple = |name: &str| {
                let start = at(name);
                [
                    f32::from_bits(hex(words[start])),
                    f32::from_bits(hex(words[start + 1])),
                    f32::from_bits(hex(words[start + 2])),
                ]
            };
            match words[0] {
                // part <case> <which> local <n> profile <n> path <n> begin <n>
                // end <n> hollow <n> physical 1 buoyancy 1 convex 0 scale <nx>
                // <ny> size <3> pos <3> density <f> friction <f> restitution
                // <f> gravity <f> rot <4>
                "part" => {
                    // Past the part's own name at index 2, which is the word
                    // "hollow" for the part these lines are about and would
                    // otherwise be read as the profile's hollow.
                    let after =
                        |name: &str| words.iter().skip(3).position(|w| *w == name).expect(name) + 4;
                    let u16_at = |name: &str| words[after(name)].parse::<u16>().expect(name);
                    let u8_at = |name: &str| words[at(name)].parse::<u8>().expect(name);
                    let which = words[2];
                    assert_eq!(words[at("physical")], "1", "{which} is physical");
                    assert_eq!(words[at("buoyancy")], "1", "{which} holds its place");
                    let local: u32 = words[at("local")].parse().expect("local");
                    let size = triple("size");
                    // The classification `CookPrimShape`'s fast path makes
                    // (`JoltScene.cs` 1229–1260), as the region scene makes it
                    // before the hand-off: the uncut box, sphere or cylinder of
                    // the fast path, and the mesher's extrusion otherwise. The
                    // cylinder case's child reads back a Circle profile on a
                    // straight extrusion, which is the fast path's cylinder and
                    // the one shape the cook gives an axis correction.
                    let shape = match crate::analytic_shape(
                        u8_at("profile") & 0x0F,
                        u8_at("path"),
                        crate::PrimCuts {
                            profile_begin: u16_at("begin"),
                            profile_end: u16_at("end"),
                            profile_hollow: u16_at("hollow"),
                            path_twist: 0,
                            path_twist_begin: 0,
                            path_begin: 0,
                            path_end: 0,
                            path_taper_x: 0,
                            path_taper_y: 0,
                            path_scale_x: u8_at("scale"),
                            path_scale_y: words[at("scale") + 1].parse().expect("scale y"),
                            path_shear_x: 0,
                            path_shear_y: 0,
                        },
                        size,
                    ) {
                        Some(analytic) => ScenePrimShape::Analytic(analytic),
                        None => ScenePrimShape::Profile(ProfilePrim {
                            profile_begin: u16_at("begin"),
                            profile_end: u16_at("end"),
                            path_begin: 0,
                            path_end: 0,
                            profile_curve: u8_at("profile"),
                            path_curve: u8_at("path"),
                            profile_hollow: u16_at("hollow"),
                            path_scale_x: u8_at("scale"),
                            path_scale_y: words[at("scale") + 1].parse().expect("scale y"),
                            path_shear_x: 0,
                            path_shear_y: 0,
                            path_twist: 0,
                            path_twist_begin: 0,
                            path_taper_x: 0,
                            path_taper_y: 0,
                            path_skew: 0,
                            path_radius_offset: 0,
                            path_revolutions: 0,
                            size,
                        }),
                    };
                    fixture.parts.push((
                        words[1].to_owned(),
                        which.to_owned(),
                        ScenePrim {
                            local,
                            shape,
                            position: triple("pos"),
                            rotation: [
                                f32::from_bits(hex(words[at("rot")])),
                                f32::from_bits(hex(words[at("rot") + 1])),
                                f32::from_bits(hex(words[at("rot") + 2])),
                                f32::from_bits(hex(words[at("rot") + 3])),
                            ],
                            sensor: false,
                            phantom: false,
                            physical: true,
                            convex: words[at("convex")] == "1",
                            // Buoyancy 1 is asserted above: the body feels
                            // (1 - buoyancy) of the region's gravity
                            // (`JoltPrim.cs` 1614, 1818), so it holds the place
                            // it was placed at and the rays read a pose the step
                            // does not move.
                            dynamics: Some(PrimDynamics {
                                density: real("density"),
                                gravity_modifier: real("gravity"),
                                buoyancy: 1.0,
                            }),
                            link_root: local,
                            friction: real("friction"),
                            restitution: real("restitution"),
                        },
                    ));
                }
                "state" => {
                    let read = fixture.read(words[1], words[2], words[3]);
                    read.handle = words[at("handle")].parse().expect("handle");
                    read.size = triple("size");
                    read.pos = triple("pos");
                    read.vel = triple("vel");
                }
                "cook" => {
                    let read = fixture.read(words[1], words[2], words[3]);
                    read.hulls = words[at("hulls")].parse().expect("hulls");
                    read.volume_bits =
                        u64::from_str_radix(words[at("volume")], 16).expect("volume");
                    read.factor_bits = hex(words[at("factor")]);
                    read.cost_bits = hex(words[at("cost")]);
                    read.mass_bits = hex(words[at("mass")]);
                    // The label runs to the end of the line and holds a space
                    // ("hulls(prim x4)"), as it does in `prim-cells.txt`.
                    read.kind = words[at("kind")..].join(" ");
                }
                "touch" => {
                    let touch = fixture.touch(words[1], words[2]);
                    touch.land = words[at("land")] == "1";
                    let ids = words[at("ids")];
                    if ids != "none" {
                        touch.ids = ids.split(',').map(|id| id.parse().expect("id")).collect();
                    }
                }
                // ray <case> <phase> <name> origin <3> dir <3> len <f>
                "ray" => {
                    fixture.rays.push((
                        (
                            words[1].to_owned(),
                            words[2].to_owned(),
                            words[3].to_owned(),
                        ),
                        ResizeRay {
                            name: words[3].to_owned(),
                            origin: triple("origin"),
                            direction: triple("dir"),
                            length: real("len"),
                            limit: 0,
                            want: 0,
                            hits: Vec::new(),
                        },
                    ));
                    current = Some(fixture.rays.len() - 1);
                }
                "span" => {
                    let index = current.expect("a span follows its ray");
                    let ray = &mut fixture.rays[index].1;
                    assert_eq!(ray.name, words[3], "a span follows its ray");
                    ray.limit = words[4].parse().expect("span limit");
                    ray.want = words[5].parse().expect("span count");
                }
                // hit <case> <phase> <name> <body> <user data> <child user data>
                // <distance> <point 3> <normal 3>
                "hit" => {
                    let index = current.expect("a hit follows its ray");
                    let ray = &mut fixture.rays[index].1;
                    assert_eq!(ray.name, words[3], "a hit follows its ray");
                    ray.hits.push(ResizeHit {
                        body: words[4].parse().expect("body"),
                        user_data: words[5].parse().expect("user data"),
                        child_user_data: words[6].parse().expect("child user data"),
                        distance_bits: hex(words[7]),
                        point: [hex(words[8]), hex(words[9]), hex(words[10])],
                        normal: [hex(words[11]), hex(words[12]), hex(words[13])],
                    });
                }
                // watch <case> local <id> t <f> <event> <id>, the event "start",
                // "end", "update", "land start" or "land end".
                "watch" => {
                    let time = words.iter().position(|w| *w == "t").expect("t");
                    fixture.events.push((
                        words[1].to_owned(),
                        words[time + 2..words.len() - 1].join(" "),
                    ));
                }
                "format" | "channel" | "scenario" | "baseline" | "rate_hz" | "physics_rate_hz"
                | "reads" | "heartbeat" | "beats" | "terrain" | "filter" | "ray_span"
                | "source_size" | "source_shape" | "source_rebuild" | "source_linked"
                | "source_compound" | "source_mass" | "source_count" | "source_cells"
                | "source_guard" => {}
                other => panic!("unknown resize record {other}"),
            }
        }
        // The link a case gives: a case that places a `root` welds the rest of its
        // parts as that root's children, so every part of it answers to the root's
        // local id, and the root answers to itself.
        for case in ["link", "linkroot", "cyl", "cylroot"] {
            let Some(root) = fixture
                .parts
                .iter()
                .find(|(found, which, _)| found == case && which == "root")
                .map(|(_, _, prim)| prim.local)
            else {
                // A case the recording does not carry is skipped rather than
                // panicked on: the test that reads it fails on its own assert
                // that the case is there, with the case's name in it.
                continue;
            };
            for (found, _, prim) in fixture.parts.iter_mut() {
                if found == case {
                    prim.link_root = root;
                }
            }
        }
        for (_, ray) in &fixture.rays {
            assert_eq!(
                ray.hits.len(),
                ray.want,
                "{}: the recording answers {} of a span of {}",
                ray.name,
                ray.hits.len(),
                ray.limit
            );
            assert!(
                ray.limit > 0,
                "{}: the recording casts it at a span of 0",
                ray.name
            );
        }
        fixture
    }

    /// The pose the recording read back at every phase of one case: buoyancy 1
    /// leaves the body at the place it was placed at, and `Rebuild` swaps the new
    /// shape on with `recomputeMass: false`, so the body keeps its transform and
    /// its velocity. Both sides of this compare are the parsed recording — one
    /// case and part's state words at every phase must be the same words — so it
    /// checks the recording's own stability claim and the fixture parser, not
    /// the port: it fires if a re-recording moves a body or drifts between
    /// phases, and no change to `recook_prim` can turn it red. The scene's own
    /// pose evidence for these cases is `compare_resize_rays` below, which
    /// compares every hit point bit for bit (the stated linkset allowance
    /// apart) and every distance within `RESIZE_WELDED_ULPS` at each phase, so
    /// a body the port moved fails there; and the axis and cook tests read the
    /// scene's pose directly through `Physics::scene_prim_state` (`thread.rs`:
    /// the pose, velocity and spin the part's `JoltPrim` cache holds).
    fn compare_resize_pose(fixture: &ResizeFixture, case: &str, which: &str) {
        let mut placed: Option<([u32; 3], [u32; 3])> = None;
        for (key, read) in &fixture.reads {
            if key.0 != case || key.2 != which {
                continue;
            }
            let pose = (read.pos.map(f32::to_bits), read.vel.map(f32::to_bits));
            match placed {
                None => placed = Some(pose),
                Some(was) => assert_eq!(
                    was, pose,
                    "{} {}: the body moved or was given a velocity",
                    case, key.1
                ),
            }
        }
        assert!(
            placed.is_some(),
            "{case} {which}: the recording read no pose"
        );
    }

    /// The allowance the welded compound's hit depth and normal get: four ULPs
    /// of depth and `1e-5` of one normal component, plus `1e-5` of one hit-point
    /// component on `linkroot` alone. The recording's welded side hits read one
    /// and two ULPs off at `resting` and `shrunk` and one component of the first
    /// hit's normal is `1.8e-7` off; the third case's sibling hit on the
    /// untouched east child's top face reads one ULP under `26.0`. The smallest
    /// feature these rays resolve is the `0.1` m and `0.35` m offsets of the
    /// notch ray, four orders of magnitude above the allowance, so no geometry
    /// difference reaches it. `lone` gets none of it — its cells compound matches
    /// bit for bit — and `link` gets none of the point allowance either, because
    /// every point it recorded matched the scene's exactly.
    const RESIZE_WELDED_ULPS: u32 = 4;
    const RESIZE_WELDED_NORMAL: f32 = 1e-5;
    const RESIZE_WELDED_POINT: f32 = 1e-5;

    /// Compare one phase of one case: every ray the recording cast there against
    /// the scene's own answer, bit for bit, and return the body handles the
    /// scene answered on in the order the rays came.
    ///
    /// The span, the body handle, the body's user data, the struck child and the
    /// hit point are compared bit for bit on both cases. `depth` adds the hit's
    /// distance and its normal, which the lone case matches bit for bit and the
    /// welded one does not: on the welded compound the recording's first side hit
    /// at `resting` reads distance `3FBFFFE2` and normal `BF800000 00000000
    /// 00000000` where the scene's reads `3FBFFFE3` and `BF800000 B43FFFFD
    /// 00000000`, and at `shrunk` its second reads two ULPs over `40600003` — on
    /// the same point, the same span, the same body, the same user data and the
    /// same struck child. That is the engine's own round trip through a compound
    /// child, not another hit: the plan's section 3 puts hit or miss on the
    /// linkset channel as exact and leaves the winning pair, the mass bits and
    /// the timing to the matched build, and the row puts exact geometry with the
    /// mesher compare. So the welded cases allow what `RESIZE_WELDED_ULPS` and
    /// `RESIZE_WELDED_NORMAL` state, the lone case allows nothing, and the hit
    /// point is exact on `lone` and `link` — whose recorded points match bit for
    /// bit — and carries `RESIZE_WELDED_POINT` on `linkroot` alone.
    fn compare_resize_rays(
        physics: &crate::Physics,
        fixture: &ResizeFixture,
        case: &str,
        phase: &str,
        filter: u32,
        depth: bool,
    ) -> Vec<u32> {
        // Which of the recording's hit points are exact. `linkroot`'s sibling hit
        // on the untouched east child's top face is one ULP under 26.0 in the
        // recording and exact in the scene, the same class of engine round trip
        // as the depth ULPs above; every other case's point matched bit for bit
        // and keeps an exact compare.
        let point_exact = case != "linkroot";
        let mut seen: Vec<u32> = Vec::new();
        for ray in fixture.rays(case, phase) {
            let hits = physics
                .scene_rays(ray.origin, ray.direction, ray.length, filter, ray.limit)
                .expect("rays");
            assert_eq!(hits.len(), ray.want, "{}: span", ray.name);
            for (hit, want) in hits.iter().zip(&ray.hits) {
                assert_eq!(hit.body, want.body, "{}: body handle", ray.name);
                if !seen.contains(&hit.body) {
                    seen.push(hit.body);
                }
                assert_eq!(hit.user_data, want.user_data, "{}: user data", ray.name);
                assert_eq!(
                    hit.child_user_data, want.child_user_data,
                    "{}: struck child (body {:X} sub shape {:X})",
                    ray.name, hit.body, hit.sub_shape
                );
                if depth {
                    assert_eq!(
                        hit.point.map(f32::to_bits),
                        want.point,
                        "{}: point {:X?} against {:X?}",
                        ray.name,
                        hit.point.map(f32::to_bits),
                        want.point
                    );
                    assert_eq!(
                        hit.distance.to_bits(),
                        want.distance_bits,
                        "{}: distance",
                        ray.name
                    );
                    assert_eq!(
                        hit.normal.map(f32::to_bits),
                        want.normal,
                        "{}: normal",
                        ray.name
                    );
                } else {
                    // The welded compound's round trip through a child puts the
                    // hit depth a ULP or two off. The point is exact on `link`,
                    // whose recorded points match bit for bit, and carries
                    // `RESIZE_WELDED_POINT` only on `linkroot`, where the
                    // recording's sibling hit on the untouched east child's top
                    // face reads `41CFFFFF` and the scene reads `41D00000`, one
                    // ULP at 26. Loosening it everywhere would have given up an
                    // exact check that was passing to let one case through.
                    if point_exact {
                        assert_eq!(
                            hit.point.map(f32::to_bits),
                            want.point,
                            "{}: point {:X?} against {:X?}",
                            ray.name,
                            hit.point.map(f32::to_bits),
                            want.point
                        );
                    } else {
                        for (actual, recorded) in hit.point.iter().zip(want.point) {
                            assert!(
                                (*actual - f32::from_bits(recorded)).abs() <= RESIZE_WELDED_POINT,
                                "{}: point {:X?} against {:X?}",
                                ray.name,
                                hit.point.map(f32::to_bits),
                                want.point
                            );
                        }
                    }
                    let got = hit.distance.to_bits();
                    assert!(
                        got.abs_diff(want.distance_bits) <= RESIZE_WELDED_ULPS,
                        "{}: distance {:X} against {:X}",
                        ray.name,
                        got,
                        want.distance_bits
                    );
                    for (actual, recorded) in hit.normal.iter().zip(want.normal) {
                        assert!(
                            (*actual - f32::from_bits(recorded)).abs() <= RESIZE_WELDED_NORMAL,
                            "{}: normal {:X?} against {:X?}",
                            ray.name,
                            hit.normal.map(f32::to_bits),
                            want.normal
                        );
                    }
                }
            }
        }
        assert!(
            !fixture.rays(case, phase).is_empty(),
            "{case} {phase}: the recording cast no rays there"
        );
        seen
    }

    /// The scene's own first-hit distance for every named ray of one phase, in
    /// the recording's ray order. These must be captured while the scene stands
    /// in that phase: a later phase's cast answers the geometry the rebuilds
    /// already replaced, and the recording's words are not a substitute for the
    /// scene's — a relation between two phases' distances is a claim about what
    /// the port answers, not about what the recording read. The cast is the one
    /// `compare_resize_rays` makes, with the recording's own ray parameters, so
    /// the two see the same answer.
    fn scene_first_distances(
        physics: &crate::Physics,
        fixture: &ResizeFixture,
        case: &str,
        phase: &str,
        filter: u32,
    ) -> Vec<(String, f32)> {
        fixture
            .rays(case, phase)
            .iter()
            .map(|ray| {
                let hits = physics
                    .scene_rays(ray.origin, ray.direction, ray.length, filter, ray.limit)
                    .expect("rays");
                (ray.name.clone(), hits.first().expect("a hit").distance)
            })
            .collect()
    }

    /// Every scene hit's struck child for one phase's rays, captured while the
    /// scene stands in that phase, in the recording's ray and hit order. As
    /// above, the cast is `compare_resize_rays`' own, which compares every hit's
    /// struck child against the recording bit for bit.
    fn scene_struck_children(
        physics: &crate::Physics,
        fixture: &ResizeFixture,
        case: &str,
        phase: &str,
        filter: u32,
    ) -> Vec<u32> {
        let mut struck = Vec::new();
        for ray in fixture.rays(case, phase) {
            let hits = physics
                .scene_rays(ray.origin, ray.direction, ray.length, filter, ray.limit)
                .expect("rays");
            struck.extend(hits.iter().map(|hit| hit.child_user_data));
        }
        struck
    }

    /// Q137 (P3.41b): a size change and a shape change on a hollow prim whose
    /// cells rebuild, on the linkset channel — "rest, terrain, mesh, casts and
    /// linksets" in the plan's section 3, where ids, parent, filter, hit or miss
    /// and removal are exact and the exact winning pair, the mass bits and the
    /// timing stay matched-build evidence.
    ///
    /// The recording places a hollow box (`ProfileHollow` 25000), physical with
    /// buoyancy 1 so it holds the place it was placed at over flat 25 m terrain,
    /// changes its `Size` from 1 x 1 x 1 to 1 x 1 x 0.5 and then its `Shape` to a
    /// cut box (`ProfileBegin` 9375), and reads every phase back from the actor
    /// and the backend. `Rebuild` (`JoltPrim.cs` 960–984) keeps the body of a
    /// part that is neither a welded child nor a compound root: it cooks the new
    /// shape, swaps it on with `SetBodyShape(..., recomputeMass: false)` so the
    /// body stays at its transform, writes the mass the new shape gives and
    /// releases the old handle. So the handle is the same at all four phases,
    /// the backend's live body count does not grow, and every ray is compared
    /// bit for bit against the geometry the swap left behind.
    ///
    /// "Old collisions disappear" is the watch losing the land: the part rests on
    /// the terrain from the first step and the shrink lifts its bottom 0.25 m off
    /// it, which the scene's own contact reports show in the same namespace as
    /// the handles. The cook's hull count, weight and factor are the recording's
    /// measured numbers for this row and are not compared as bits: the winning
    /// pair is matched-build evidence.
    #[test]
    fn a_resized_hollow_keeps_its_body_and_answers_the_recorded_rays() {
        let _hold = hold_jolt();
        let recording = include_str!("../../../fixtures/jolt-record/resize-cells.txt");
        let fixture = resize_fixture(recording);
        let terrain =
            f32::from_bits(u32::from_str_radix(fixture_word(recording, "terrain"), 16).unwrap());
        let filter: u32 = fixture_word(recording, "filter").parse().unwrap();
        assert_eq!(filter, QUERY_STATIC | QUERY_DYNAMIC);
        let config = ferroan_config::Config::parse(
            "[Startup]\nphysics = Jolt\n[Jolt]\nPhysicsStepRate = 0\n",
        )
        .expect("config");
        let physics = crate::Physics::start_unbudgeted(&config, 1.0 / 11.0).expect("thread");
        physics
            .set_scene_terrain(&level_map(terrain))
            .expect("terrain");

        let placed_parts = fixture.placed("lone");
        assert_eq!(placed_parts.len(), 1, "the lone case places one part");
        let local = placed_parts[0].local;
        assert_eq!(
            physics
                .sync_scene_prims(Vec::new(), placed_parts)
                .expect("sync"),
            1
        );
        let placed = fixture.find("lone", "placed", "hollow").expect("a read");
        let handle = placed.handle;

        // The harness reads a phase before the step that follows it
        // (`Harness.cs` 1908–1919): `placed` before the first simulate,
        // `resting` after one, `shrunk` after the step that ran with the new
        // size and `notched` after the step that ran with the new shape.
        compare_resize_rays(&physics, &fixture, "lone", "placed", filter, true);
        physics.heartbeat(1.0 / 11.0).expect("heartbeat");
        compare_resize_rays(&physics, &fixture, "lone", "resting", filter, true);
        compare_resize_pose(&fixture, "lone", "hollow");
        let resting = fixture
            .found_touch("lone", "resting")
            .expect("a touch line");
        assert!(
            resting.land || !resting.ids.is_empty(),
            "the recording touched nothing after the first step"
        );
        let touched = physics.scene_contacts().expect("contacts");
        assert!(
            touched
                .iter()
                .any(|report| report.a == handle || report.b == handle),
            "the part reported no contact after the first step"
        );

        // The mass the worker caches for the part, read the way the pin reads
        // its body record: `SetLoneBodyMass` goes through `SetBodyMass` or
        // `SetBodyDensity`, both of which write `JoltBodyRecord.Mass`
        // (`JoltPhysicsBackend.cs` 2413 and 2610), and `GetBodyMass` (2520–2523)
        // reads that record and not the engine. The recording's own `Mass`
        // column carries the direction — `40F0000A` at `placed` and `resting`,
        // `4070000A` at `shrunk`, `40820005` at `notched` — and the bits the
        // scene writes stay matched-build evidence, so only the direction is
        // compared here.
        let rested = physics
            .scene_prim_state(local)
            .expect("state")
            .expect("the scene holds the part");

        let resized = fixture.part("lone", "resize").expect("the resize input");
        assert_eq!(
            physics.recook_scene_prims(vec![resized]).expect("recook"),
            1,
            "the scene holds the part"
        );
        physics.heartbeat(1.0 / 11.0).expect("heartbeat");
        compare_resize_rays(&physics, &fixture, "lone", "shrunk", filter, true);
        let shrunk = fixture.find("lone", "shrunk", "hollow").expect("a read");
        assert_eq!(shrunk.handle, handle, "the size change replaced the body");
        let shrunk_state = physics
            .scene_prim_state(local)
            .expect("state")
            .expect("the scene holds the part");
        assert!(
            shrunk_state.body_mass < rested.body_mass,
            "the re-cook left the body record's mass at the mass the part was created with: {} then {}",
            rested.body_mass,
            shrunk_state.body_mass
        );
        assert!(
            shrunk_state.mass < rested.mass,
            "the re-cook left the part's mass at the mass it was created with: {} then {}",
            rested.mass,
            shrunk_state.mass
        );
        let lifted = physics.scene_contacts().expect("contacts");
        assert!(
            !lifted
                .iter()
                .any(|report| report.a == handle || report.b == handle),
            "the shrink kept the contact the old geometry had"
        );

        let reshaped = fixture.part("lone", "reshape").expect("the reshape input");
        assert_eq!(
            physics.recook_scene_prims(vec![reshaped]).expect("recook"),
            1,
            "the scene holds the part"
        );
        physics.heartbeat(1.0 / 11.0).expect("heartbeat");
        compare_resize_rays(&physics, &fixture, "lone", "notched", filter, true);
        let notched = fixture.find("lone", "notched", "hollow").expect("a read");
        assert_eq!(notched.handle, handle, "the shape change replaced the body");
        let notched_state = physics
            .scene_prim_state(local)
            .expect("state")
            .expect("the scene holds the part");
        assert!(
            notched_state.body_mass > shrunk_state.body_mass,
            "the shape change did not move the body record's mass the way the recording's does: {} then {}",
            shrunk_state.body_mass,
            notched_state.body_mass
        );
        // The measured numbers the row asks for, read as the discrete facts they
        // are: the size change re-cooks the unit shape and scales it, so the
        // weight and the mass follow the size while the hull count and the
        // complexity do not move, and the shape change replaces the cells, so
        // all three do. The bits themselves are matched-build evidence.
        assert!(
            shrunk.volume_bits < placed.volume_bits,
            "the smaller part did not weigh less"
        );
        assert!(
            f32::from_bits(shrunk.mass_bits) < f32::from_bits(placed.mass_bits),
            "the smaller part did not weigh less"
        );
        assert_eq!(
            shrunk.hulls, placed.hulls,
            "the size change moved the hull count"
        );
        assert_eq!(
            shrunk.cost_bits, placed.cost_bits,
            "the size change moved the complexity"
        );
        assert_eq!(
            shrunk.factor_bits, placed.factor_bits,
            "the size change moved the mass factor"
        );
        assert_eq!(
            shrunk.size[2],
            placed.size[2] / 2.0,
            "the recorded size is not the size the harness set"
        );
        assert_ne!(notched.hulls, placed.hulls, "the cells did not rebuild");
        assert_ne!(notched.kind, placed.kind, "the cook label did not move");
        assert_ne!(
            notched.factor_bits, placed.factor_bits,
            "the shape change did not move the mass factor"
        );
        // The watch is the recording's collision record, and the touch lines are
        // what the actor's collision updates derived from it: the land starts at
        // the first step and the shrink lifts the part off it, so the two phases
        // read differently — the same fact the scene's own contact reports above
        // carry in the namespace of the handles.
        let events: Vec<&str> = fixture
            .events
            .iter()
            .filter(|(case, _)| case == "lone")
            .map(|(_, event)| event.as_str())
            .collect();
        assert!(
            events.contains(&"land start"),
            "the watch logged no land start: {events:?}"
        );
        let shrunk_touch = fixture.found_touch("lone", "shrunk").expect("a touch line");
        assert_ne!(
            (resting.land, &resting.ids),
            (shrunk_touch.land, &shrunk_touch.ids),
            "the shrink did not change what the part touches"
        );
    }

    /// Q137: `JoltPrim.Size`'s refusal. `NonFiniteGuard.OkSize`
    /// (`NonFiniteGuard.cs` 53) is finite and strictly positive on every axis,
    /// and `Size` returns before the assignment when it refuses (`JoltPrim.cs`
    /// 1146), so a refused size leaves the body, the shape and the pose alone.
    /// `recook_prim` carries the same three-part guard `sync_prims` already makes
    /// on placement and refuses before it cooks, so a refused part is reported as
    /// not applied and the body still answers every ray on the geometry it had.
    /// `Shape` runs no such guard, so the refusal is the size's alone.
    #[test]
    fn a_refused_size_leaves_the_placed_part_alone() {
        let _hold = hold_jolt();
        let recording = include_str!("../../../fixtures/jolt-record/resize-cells.txt");
        let fixture = resize_fixture(recording);
        let terrain =
            f32::from_bits(u32::from_str_radix(fixture_word(recording, "terrain"), 16).unwrap());
        let filter: u32 = fixture_word(recording, "filter").parse().unwrap();
        let config = ferroan_config::Config::parse(
            "[Startup]\nphysics = Jolt\n[Jolt]\nPhysicsStepRate = 0\n",
        )
        .expect("config");
        let physics = crate::Physics::start_unbudgeted(&config, 1.0 / 11.0).expect("thread");
        physics
            .set_scene_terrain(&level_map(terrain))
            .expect("terrain");

        let placed = fixture.placed("lone");
        assert_eq!(placed.len(), 1, "the lone case places one part");
        let parts = placed.clone();
        assert_eq!(
            physics.sync_scene_prims(Vec::new(), placed).expect("sync"),
            1
        );
        compare_resize_rays(&physics, &fixture, "lone", "placed", filter, true);

        // A non-finite axis, a zero one and a negative one, which `OkSize` refuses
        // all three, and a non-finite pose with them.
        for bad in [[f32::NAN, 1.0, 1.0], [1.0, 0.0, 1.0], [-1.0, 1.0, 1.0]] {
            let mut prim = parts[0];
            if let ScenePrimShape::Profile(profile) = &mut prim.shape {
                profile.size = bad;
            } else {
                panic!("the fixture's part is a profile");
            }
            assert_eq!(
                physics.recook_scene_prims(vec![prim]).expect("recook"),
                0,
                "a size of {bad:?} was applied"
            );
        }
        let mut prim = parts[0];
        prim.position = [f32::NAN, 0.0, 0.0];
        assert_eq!(
            physics.recook_scene_prims(vec![prim]).expect("recook"),
            0,
            "a non-finite pose was applied"
        );

        // The part is exactly what it was: no body was replaced, no shape was
        // swapped, and every ray still answers on the placed geometry bit for bit,
        // on the same handle and the same points.
        compare_resize_rays(&physics, &fixture, "lone", "placed", filter, true);
    }

    /// Q137: a refused re-cook leaves a readout and is left out of the applied
    /// count. `JoltPrim.Size`'s guard (`NonFiniteGuard.cs` 53) refuses before the
    /// assignment, so the part keeps the geometry the scene placed it with — and
    /// the frame that asked has already written the new shape into
    /// `physics_placed`, so nothing else would say the two now differ. The
    /// applied count is what the frame compares and warns on, and each refusal is
    /// noted in the call trace beside the parts that were applied, so a silent
    /// `Err(_) => {}` would leave neither.
    #[test]
    fn a_refused_recook_is_noted_and_left_out_of_the_applied_count() {
        let _hold = hold_jolt();
        let (calls, applied, refused) = run_scene(|scene| {
            scene.set_height_map(&level_map(25.0))?;
            let part = |size: [f32; 3]| ScenePrim {
                local: 7701,
                shape: crate::ScenePrimShape::Analytic(crate::AnalyticShape::Box {
                    half: [size[0] / 2.0, size[1] / 2.0, size[2] / 2.0],
                }),
                position: [64.5, 64.5, 40.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
                sensor: false,
                phantom: false,
                physical: true,
                convex: false,
                dynamics: Some(crate::PrimDynamics {
                    density: 1000.0,
                    gravity_modifier: 0.0,
                    buoyancy: 0.0,
                }),
                link_root: 7701,
                friction: 0.6,
                restitution: 0.5,
            };
            assert_eq!(scene.sync_prims(&[], &[part([1.0; 3])]), 1);
            // A legal size and then the non-finite axis the guard refuses.
            let applied = scene.recook_prims(&[part([1.0, 1.0, 0.5])]);
            let refused = scene.recook_prims(&[part([f32::NAN, 1.0, 1.0])]);
            Ok((scene.calls.clone(), applied, refused))
        });
        assert_eq!(applied, 1, "the legal size was not applied");
        assert_eq!(refused, 0, "the non-finite axis was applied");
        // 7701 is `1E15`: the trace writes a local id in hex, as it writes every
        // other one.
        assert!(
            calls
                .iter()
                .any(|line| line.starts_with("Rebuild prim user=1E15")),
            "the applied part was not noted\n{}",
            calls.join("\n")
        );
        assert!(
            calls
                .iter()
                .any(|line| line.starts_with("RecookRejected prim=1E15 size=7FC00000")),
            "the refusal left no readout\n{}",
            calls.join("\n")
        );
    }

    /// Q137 review: a re-cook carries the new size onto the part's wake box.
    /// The pin's `Size` setter (`JoltPrim.cs` 1141–1151) writes `_size` before
    /// `Rebuild`, so the `WakeWhatRestsOn` query (1129–1137) that the next
    /// `SetContactMaterial` (1431) runs for a non-physical part reads the
    /// resized `_size * 0.5`. Q154 stores that box per part as `place` at the
    /// placement size, and `set_contact_material` queries it; before this row
    /// a scale edit went through remove and place, which rebuilt the box, but
    /// `shape_only` now routes it to `recook_prim`, which has to carry the new
    /// half extents onto it.
    ///
    /// The witness is a dynamic box asleep on the terrain 1.5 m east of a
    /// static 1 m platform's centre: a material set while the platform is
    /// still 1 m leaves it asleep — the placement box misses it, as the pin's
    /// would before `Size` changes — and the same set after a re-cook to 4 m
    /// wakes it, because the query box now reaches. Without the carry the
    /// post-resize half stays 0.5 and the witness stays asleep. The witness is
    /// a box and not the review's ball because a sphere on the terrain keeps
    /// rolling on its impact spin — Jolt has no rolling resistance — and never
    /// sleeps; the boxes at rest in the recordings do.
    #[test]
    fn a_resized_static_part_wakes_around_its_new_box() {
        let _hold = hold_jolt();
        let (control_active, asleep_after_recook, resized_active, stored_friction) =
            run_scene(|scene| {
                scene.set_height_map(&level_map(25.0))?;
                let heartbeat = (1.0 / HEARTBEAT_HZ) as f32;
                let platform = |size: [f32; 3]| ScenePrim {
                    local: 7701,
                    shape: crate::ScenePrimShape::Analytic(crate::AnalyticShape::Box {
                        half: [size[0] / 2.0, size[1] / 2.0, size[2] / 2.0],
                    }),
                    position: [64.5, 64.5, 26.0],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    sensor: false,
                    phantom: false,
                    physical: false,
                    convex: false,
                    dynamics: None,
                    link_root: 7701,
                    friction: 0.6,
                    restitution: 0.5,
                };
                // A half-metre dynamic box, its bottom exactly on the terrain
                // as the resize recording places its parts, 1.5 m east of the
                // platform's centre: inside the 4 m box's reach, a whole metre
                // outside the 1 m one.
                let witness = ScenePrim {
                    local: 7702,
                    shape: crate::ScenePrimShape::Analytic(crate::AnalyticShape::Box {
                        half: [0.25, 0.25, 0.25],
                    }),
                    position: [66.0, 64.5, 25.25],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    sensor: false,
                    phantom: false,
                    physical: true,
                    convex: false,
                    dynamics: Some(crate::PrimDynamics {
                        density: 1000.0,
                        gravity_modifier: 1.0,
                        buoyancy: 0.0,
                    }),
                    link_root: 7702,
                    friction: 0.6,
                    restitution: 0.5,
                };
                assert_eq!(scene.sync_prims(&[], &[platform([1.0; 3]), witness]), 2);
                // The box settles and falls asleep, as a body at rest does;
                // the loop fails loudly rather than testing nothing if it
                // never does.
                let mut slept = false;
                for _ in 0..300 {
                    scene.activate_more();
                    scene.update(heartbeat, 6).expect("step");
                    if !scene.prim_read(7702).expect("the witness read").active {
                        slept = true;
                        break;
                    }
                }
                assert!(slept, "the witness box never slept on the terrain");
                // The control: at the placement size the wake box is the one
                // the part was placed with, and it does not reach the witness.
                assert_eq!(scene.set_prim_friction(7701, 0.9), PrimSet::Applied);
                let control_active = scene.prim_read(7702).expect("the witness read").active;
                // The resize: the re-cook swaps the 4 m shape onto the
                // platform's body and carries the new half extents onto its
                // wake box. The re-cook itself wakes nothing — the shape swap
                // is `DontActivate` — and the witness is still asleep here, so
                // the set below is the only thing that can wake it.
                assert_eq!(scene.recook_prims(&[platform([4.0; 3])]), 1);
                let asleep_after_recook = scene.prim_read(7702).expect("the witness read").active;
                // The pin wakes the witness here: `SetContactMaterial` runs
                // `WakeWhatRestsOn` around the new `_size * 0.5` (1129–1137,
                // 1431), and the query box now covers it.
                assert_eq!(scene.set_prim_friction(7701, 0.8), PrimSet::Applied);
                let resized_active = scene.prim_read(7702).expect("the witness read").active;
                let stored_friction = scene.prim_read(7701).expect("the platform read").friction;
                Ok((
                    control_active,
                    asleep_after_recook,
                    resized_active,
                    stored_friction,
                ))
            });
        assert!(
            !control_active,
            "the 1 m box woke the witness 1.5 m from its centre"
        );
        assert!(!asleep_after_recook, "the re-cook itself woke the witness");
        assert!(
            resized_active,
            "the 4 m box did not wake the witness it now covers"
        );
        assert_eq!(
            stored_friction, 0.8,
            "the stored friction did not follow the set"
        );
    }

    /// A 50 % hollow box, the square hole 0.5 m across along Z: the same
    /// profile `camera_ray.rs`'s test module builds, written out here so this
    /// module's test needs no fixture parser.
    fn hollow_box(size: [f32; 3]) -> ProfilePrim {
        ProfilePrim {
            profile_begin: 0,
            profile_end: 0,
            path_begin: 0,
            path_end: 0,
            profile_curve: 1,
            path_curve: 16,
            profile_hollow: 25000,
            path_scale_x: 100,
            path_scale_y: 100,
            path_shear_x: 0,
            path_shear_y: 0,
            path_twist: 0,
            path_twist_begin: 0,
            path_taper_x: 0,
            path_taper_y: 0,
            path_skew: 0,
            path_radius_offset: 0,
            path_revolutions: 0,
            size,
        }
    }

    /// Q136: a part the frame re-cooks keeps the descriptor the toggle
    /// re-cooks from. `JoltPrim.Size` and `Shape` (`JoltPrim.cs` 1141–1168)
    /// leave the new `_size` and `_pbs` on the actor before `Rebuild`
    /// (1141–1153, 1155–1163), and `RecreateBody` — the toggle to physical —
    /// cooks from those live fields (1196–1221), so a resize that reached only
    /// the body would leave the next toggle rebuilding the part at the size it
    /// was placed with. The entry's `prim` is that actor's store.
    ///
    /// The expectation is the geometry and the documented density scale and not
    /// this code: a cube of side `s` weighs `s³ × density × 0.01`, `PhysicalDensity`
    /// scaling the stored density by 0.01 (`JoltPrim.cs` 1291–1311) and
    /// `LoneMass` weighing the cooked shape's own volume for a part the cook
    /// gave no mass volume (1320–1332). So the 1 m cube the resize replaces
    /// weighs 10 kg and the 2 m cube it becomes weighs 80. The control is placed
    /// at the resized size and never re-cooked, so the two must agree and no
    /// answer here is read back from the path under test.
    #[test]
    fn a_resized_static_part_toggles_physical_at_its_new_size() {
        let _hold = hold_jolt();
        let (resized, control) = run_scene(|scene| {
            let cube = |local: u32, side: f32, at: [f32; 3]| ScenePrim {
                local,
                shape: crate::ScenePrimShape::Analytic(crate::AnalyticShape::Box {
                    half: [side * 0.5, side * 0.5, side * 0.5],
                }),
                position: at,
                rotation: [0.0, 0.0, 0.0, 1.0],
                sensor: false,
                phantom: false,
                physical: false,
                convex: false,
                dynamics: None,
                link_root: local,
                friction: 0.6,
                restitution: 0.5,
            };
            let dynamics = || crate::PrimDynamics {
                density: 1000.0,
                gravity_modifier: 1.0,
                buoyancy: 0.0,
            };
            // Six metres apart, each a metre to a metre and a half from its own
            // centre, so neither body reaches the other.
            assert_eq!(
                scene.sync_prims(&[], &[cube(7701, 1.0, [64.5, 64.5, 26.0]),
                    cube(7702, 2.0, [70.5, 64.5, 26.0])]),
                2
            );
            // The resize the frame routes: `shape_only`'s batch, this part's
            // shape and nothing else of its descriptor.
            assert_eq!(scene.recook_prims(&[cube(7701, 2.0, [64.5, 64.5, 26.0])]), 1);
            // The toggle, which `RecreateBody` runs on the actor's live fields.
            assert!(
                scene
                    .set_prim_physical(7701, true, Some(dynamics()))
                    .expect("the resized part's toggle")
                    .applied,
                "the toggle on the resized part did not apply"
            );
            assert!(
                scene
                    .set_prim_physical(7702, true, Some(dynamics()))
                    .expect("the control's toggle")
                    .applied,
                "the toggle on the control did not apply"
            );
            Ok((
                scene.prim_mass(7701).expect("the resized part's mass"),
                scene.prim_mass(7702).expect("the control's mass"),
            ))
        });
        assert!(
            (resized - 80.0).abs() < 0.01,
            "the resized part weighs {resized} kg, not the 80 kg a 2 m cube gives"
        );
        assert!(
            (control - 80.0).abs() < 0.01,
            "the control weighs {control} kg, so the expectation itself is wrong"
        );
        assert!(
            (resized - 10.0).abs() > 1.0,
            "the resized part still weighs {} kg, what its 1 m placement gave",
            resized
        );
        assert!(
            (resized - control).abs() < 0.001,
            "the resized part weighs {resized} kg and the part placed at the same size {control} kg"
        );
    }

    /// Q136: the four cook facts a re-cook leaves on the actor follow it into
    /// the entry the readout answers. `CookOwnShape` rewrites `_shapeKind`'s
    /// side, `HullCount`, `_massVolume` and `_massFactor` on every cook
    /// (`JoltPrim.cs` 405–427) and `Rebuild` runs it (972–974), so a re-cook
    /// that kept the placement's facts answers the old shape's kind and weight
    /// for the new one — through `prim_body_state` (409–424's readout), through
    /// the `weld`'s carry onto a rebuilt child, and through the `delink` that
    /// gives a welded part its entry back.
    ///
    /// The expected facts are the control part's. 7703 is placed with the very
    /// profile 7701 is re-cooked to and never re-cooked, so a part that carries
    /// its new cook answers exactly what that part answers, and one that keeps
    /// the placement's answers the analytic box's instead. The first assertion
    /// is what makes the comparison mean anything: the control is not an
    /// analytic part, so the four cannot agree by both sides being the box.
    #[test]
    fn a_recooking_to_a_cut_shape_answers_the_new_cook_facts() {
        let _hold = hold_jolt();
        let (facts_agree, mass_gap, control_kind) = run_scene(|scene| {
            let static_prim = |local: u32, shape: crate::ScenePrimShape, at: [f32; 3]| ScenePrim {
                local,
                shape,
                position: at,
                rotation: [0.0, 0.0, 0.0, 1.0],
                sensor: false,
                phantom: false,
                physical: false,
                convex: false,
                dynamics: None,
                link_root: local,
                friction: 0.6,
                restitution: 0.5,
            };
            let dynamics = || crate::PrimDynamics {
                density: 1000.0,
                gravity_modifier: 1.0,
                buoyancy: 0.0,
            };
            let cut = hollow_box([1.0, 1.0, 1.0]);
            assert_eq!(
                scene.sync_prims(
                    &[],
                    &[
                        static_prim(
                            7701,
                            crate::ScenePrimShape::Analytic(crate::AnalyticShape::Box {
                                half: [0.5, 0.5, 0.5]
                            }),
                            [64.5, 64.5, 26.0]
                        ),
                        static_prim(7703, crate::ScenePrimShape::Profile(cut), [70.5, 64.5, 26.0]),
                    ]
                ),
                2
            );
            // What a part placed as this cut shape answers, before any re-cook.
            let control = scene.prim_body_state(7703).expect("the control's readout");
            assert_ne!(
                control.kind,
                PrimCookKind::Analytic,
                "the control is not the shape under test, so its facts prove nothing"
            );
            // The resize the frame routes: the box becomes the control's profile
            // at the control's size, and nothing else of the descriptor changes.
            assert_eq!(
                scene.recook_prims(&[static_prim(
                    7701,
                    crate::ScenePrimShape::Profile(cut),
                    [64.5, 64.5, 26.0]
                )]),
                1
            );
            let recooked = scene.prim_body_state(7701).expect("the recooked part's readout");
            let facts_agree = recooked.kind == control.kind
                && recooked.hulls == control.hulls
                && recooked.mass_volume_bits == control.mass_volume_bits
                && recooked.mass_factor_bits == control.mass_factor_bits;
            // The toggle re-cooks from the descriptor, so the two parts must now
            // weigh the same: the cut shape's cells volume times the density.
            assert!(
                scene
                    .set_prim_physical(7701, true, Some(dynamics()))
                    .expect("the recooked part's toggle")
                    .applied
            );
            assert!(
                scene
                    .set_prim_physical(7703, true, Some(dynamics()))
                    .expect("the control's toggle")
                    .applied
            );
            let recooked_mass = scene.prim_mass(7701).expect("the recooked part's mass");
            let control_mass = scene.prim_mass(7703).expect("the control's mass");
            Ok((facts_agree, recooked_mass - control_mass, control.kind))
        });
        assert!(
            facts_agree,
            "the re-cooked part's cook facts are not the cut shape's: the control cooked {:?}",
            control_kind
        );
        assert!(
            mass_gap.abs() < 0.001,
            "the re-cooked part weighs {} kg off the part placed as the same cut shape",
            mass_gap
        );
    }

    /// Q137: a re-cook of one child rebuilds the root's compound from every part
    /// the root holds, not from the part that changed. A viewer that resizes one
    /// child of a three-part linkset hands the worker that child alone —
    /// `sync_prim_bodies` sends back only the parts whose shape changed — and
    /// `RebuildCompoundNow` (`JoltPrim.cs` 2070–2142) then replaces the root's
    /// body with one compound of the root and all of its children. `RecookLinkedShape`
    /// (494–509) never removes a sibling, so the unchanged parts are the witness:
    /// a ray across the linkset must still name each of them as its struck child
    /// after the re-cook, on the one body that answers for all three.
    #[test]
    fn a_recooking_one_child_keeps_its_siblings_in_the_compound() {
        let _hold = hold_jolt();
        let config = ferroan_config::Config::parse(
            "[Startup]\nphysics = Jolt\n[Jolt]\nPhysicsStepRate = 0\n",
        )
        .expect("config");
        let physics = crate::Physics::start_unbudgeted(&config, 1.0 / 11.0).expect("thread");
        physics
            .set_scene_terrain(&level_map(25.0))
            .expect("terrain");
        // Static | Dynamic, as the resize recording casts: the terrain stays out,
        // so a ray answers on the linkset and not on the ground under it.
        let filter: u32 = QUERY_STATIC | QUERY_DYNAMIC;
        let root = 7801;
        let west = 7802;
        let east = 7803;
        let part = |local: u32, link: u32, x: f32, half: [f32; 3]| ScenePrim {
            local,
            shape: crate::ScenePrimShape::Analytic(crate::AnalyticShape::Box { half }),
            position: [x, 64.5, 40.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            sensor: false,
            phantom: false,
            physical: true,
            convex: false,
            // Buoyancy 1 leaves each part at the place it was placed at, so the
            // ray reads the geometry and not a fall.
            dynamics: Some(crate::PrimDynamics {
                density: 1000.0,
                gravity_modifier: 0.0,
                buoyancy: 1.0,
            }),
            link_root: link,
            friction: 0.6,
            restitution: 0.5,
        };
        assert_eq!(
            physics
                .sync_scene_prims(
                    Vec::new(),
                    vec![
                        part(root, root, 64.5, [0.5; 3]),
                        part(west, root, 66.5, [0.5; 3]),
                        part(east, root, 68.5, [0.5; 3]),
                    ],
                )
                .expect("sync"),
            3,
            "the linkset's three parts were not all placed"
        );
        physics.heartbeat(1.0 / 11.0).expect("heartbeat");
        let named = |hits: &[crate::SceneRayHit]| {
            let mut ids: Vec<u32> = hits.iter().map(|hit| hit.child_user_data).collect();
            ids.sort_unstable();
            ids.dedup();
            ids
        };
        let cast = || {
            physics
                .scene_rays([62.5, 64.5, 40.0], [1.0, 0.0, 0.0], 10.0, filter, 8)
                .expect("rays")
        };
        let before = cast();
        assert_eq!(
            named(&before),
            vec![root, west, east],
            "the placed linkset did not answer for all three parts"
        );

        // The west child alone is resized a quarter metre narrower in X, which is
        // what the frame hands back: only the parts whose shape changed.
        let resized = part(west, root, 66.5, [0.25, 0.5, 0.5]);
        assert_eq!(
            physics.recook_scene_prims(vec![resized]).expect("recook"),
            1,
            "the resized child was not re-cooked"
        );
        physics.heartbeat(1.0 / 11.0).expect("heartbeat");
        let after = cast();
        assert_eq!(
            named(&after),
            vec![root, west, east],
            "the re-cook of one child dropped a sibling out of the compound: {:?}",
            after
                .iter()
                .map(|hit| (hit.child_user_data, hit.distance))
                .collect::<Vec<_>>()
        );
        let first = after
            .first()
            .expect("the rebuilt compound answered nothing");
        assert!(
            after.iter().all(|hit| hit.body == first.body),
            "the rebuilt compound is not one body: {:?}",
            after.iter().map(|hit| hit.body).collect::<Vec<_>>()
        );
        // The resized part is the one that changed and the sibling is the one that
        // did not: the face the engine answers for the west child moves east by
        // the quarter metre the input took off its X half, and the face it answers
        // for the untouched east child is the same one before and after, so neither
        // dropped out of the compound nor moved in it.
        //
        // Every value below is what the scene reported for a ray the scene cast.
        // The one number the test brings is the quarter metre the input asked for,
        // which is the claim under test rather than a position read back out of
        // the geometry it placed; the absolute faces an earlier draft asserted are
        // gone with it, because they only restated that placement. What the
        // recording witnesses is the same claim with both children pinned: in
        // `linkroot` the side ray names the root and its west child and the sibling
        // ray names the east one, at all four phases across two rebuilds.
        let face = |hits: &[crate::SceneRayHit], id: u32| {
            hits.iter()
                .find(|hit| hit.child_user_data == id)
                .map(|hit| hit.point[0])
        };
        let west_before = face(&before, west).expect("the placed west child was not answered");
        let west_after = face(&after, west).expect("the re-cooked west child was not answered");
        assert!(
            (west_after - west_before - 0.25).abs() < 1e-4,
            "the re-cook did not swap the smaller shape onto the child: {west_before} then {west_after}"
        );
        let east_before = face(&before, east).expect("the placed east child was not answered");
        let east_after =
            face(&after, east).expect("the east child was not answered after the re-cook");
        assert_eq!(
            east_before, east_after,
            "the untouched sibling moved in the compound"
        );
    }

    /// Q137: a part the worker does not hold is placed again, not refused.
    /// `Rebuild` (`JoltPrim.cs` 962–984) answers `if (!_body.IsValid) Build()`,
    /// and `recook_prims`'s `Ok(false)` fallback is that branch: it removes any
    /// stale entry, admits a body and places the part, and — when it is a physical
    /// child of a root the scene holds as welded — marks that root for `rebuild`
    /// (`SceneObjectPart.AddToPhysics`, `SceneObjectPart.cs` 5123–5133), relying on
    /// `place_prim` to register the child in the root's `children`. The frame does
    /// not reach it, because it re-cooks only the parts it placed and a place the
    /// worker refused is reported by `sync_scene_prims`'s applied count and warned
    /// rather than re-cooked, so the branch is driven from the worker's own state
    /// here: a child is taken out of the scene, which unlinks it from its root's
    /// compound, and then handed back as if the frame had sent it to a re-cook.
    /// What the branch has to get right is that the child comes back *into* the
    /// compound rather than beside it, on the one body that answers for the set.
    #[test]
    fn a_part_the_worker_does_not_hold_is_placed_back_into_its_compound() {
        let _hold = hold_jolt();
        let config = ferroan_config::Config::parse(
            "[Startup]\nphysics = Jolt\n[Jolt]\nPhysicsStepRate = 0\n",
        )
        .expect("config");
        let physics = crate::Physics::start_unbudgeted(&config, 1.0 / 11.0).expect("thread");
        physics
            .set_scene_terrain(&level_map(25.0))
            .expect("terrain");
        // Static | Dynamic, as the resize recording casts: the terrain stays out.
        let filter: u32 = QUERY_STATIC | QUERY_DYNAMIC;
        let root = 7811;
        let west = 7812;
        let east = 7813;
        let part = |local: u32, link: u32, x: f32| ScenePrim {
            local,
            shape: crate::ScenePrimShape::Analytic(crate::AnalyticShape::Box { half: [0.5; 3] }),
            position: [x, 64.5, 40.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            sensor: false,
            phantom: false,
            physical: true,
            convex: false,
            // Buoyancy 1 leaves each part at the place it was placed at.
            dynamics: Some(crate::PrimDynamics {
                density: 1000.0,
                gravity_modifier: 0.0,
                buoyancy: 1.0,
            }),
            link_root: link,
            friction: 0.6,
            restitution: 0.5,
        };
        assert_eq!(
            physics
                .sync_scene_prims(
                    Vec::new(),
                    vec![
                        part(root, root, 64.5),
                        part(west, root, 66.5),
                        part(east, root, 68.5),
                    ],
                )
                .expect("sync"),
            3
        );
        physics.heartbeat(1.0 / 11.0).expect("heartbeat");
        let cast = || {
            let hits = physics
                .scene_rays([62.5, 64.5, 40.0], [1.0, 0.0, 0.0], 10.0, filter, 8)
                .expect("rays");
            let mut names: Vec<u32> = hits.iter().map(|hit| hit.child_user_data).collect();
            names.sort_unstable();
            names.dedup();
            (names, hits)
        };
        let (names, before) = cast();
        assert_eq!(
            names,
            vec![root, west, east],
            "the placed linkset is not three parts on one body"
        );

        // The child leaves the scene, which unlinks it from its root's compound:
        // `UnlinkChild` (`JoltPrim.cs` 1003–1005) takes it out of the root's list
        // and marks the root, and `RebuildCompoundNow` (2070–2142) rebuilds without
        // it. The worker no longer holds it, so the next re-cook of it is the
        // `!_body.IsValid` case.
        assert_eq!(
            physics
                .sync_scene_prims(vec![west], Vec::new())
                .expect("sync"),
            0,
            "removing the child placed something"
        );
        physics.heartbeat(1.0 / 11.0).expect("heartbeat");
        let (names, _) = cast();
        assert_eq!(
            names,
            vec![root, east],
            "the removed child was still in its root's compound"
        );

        // The frame hands it back as a re-cook: the fallback places it and marks
        // its root, which welds it into the compound again.
        assert_eq!(
            physics
                .recook_scene_prims(vec![part(west, root, 66.5)])
                .expect("recook"),
            1,
            "the part the worker does not hold was not placed"
        );
        physics.heartbeat(1.0 / 11.0).expect("heartbeat");
        let (names, after) = cast();
        assert_eq!(
            names,
            vec![root, west, east],
            "the re-placed child did not come back into its root's compound"
        );
        let first = after.first().expect("the compound answered nothing");
        assert!(
            after.iter().all(|hit| hit.body == first.body),
            "the re-placed child is not on the one compound body: {:?}",
            after.iter().map(|hit| hit.body).collect::<Vec<_>>()
        );
        // It comes back where it was placed and not somewhere else: the face the
        // engine answers for it is the face it answered before it left, which is
        // the engine's own answer on both sides and not a position the test put
        // there and read back.
        let face = |hits: &[crate::SceneRayHit], id: u32| {
            hits.iter()
                .find(|hit| hit.child_user_data == id)
                .map(|hit| hit.point[0])
        };
        assert_eq!(
            face(&before, west),
            face(&after, west),
            "the re-placed child came back at a different place: {:?} then {:?}",
            face(&before, west),
            face(&after, west)
        );
        assert!(
            face(&after, west).is_some(),
            "the re-placed child was not answered at all"
        );
    }

    /// Q137 (P3.41b) on the linkset channel: the same two changes on a hollow box
    /// welded as a child of a plain box root. A welded part takes
    /// `RecookLinkedShape` (`JoltPrim.cs` 494–509) instead of `Rebuild`: its own
    /// shape is re-cooked, the old handle released — the compound holds its own
    /// reference until the rebuild releases it — and the root is marked, so
    /// `RebuildCompoundNow` (2070–2142) replaces the root's body at the top of
    /// the next simulate. The root therefore does not keep the handle it rested
    /// with, and the old body's manifolds go with it.
    ///
    /// The scene welds at the top of the next heartbeat's drain, where C# welds
    /// at the top of the first simulate (`JoltScene.DrainDirtyLinksets`
    /// 2768–2783, which runs before that heartbeat's rays and its steps), so the
    /// link case reads from `resting`: after the first heartbeat both sides hold
    /// the same compound and the same body. The parent is what the rays name —
    /// the root's local id as the body's user data and the welded child's as
    /// the struck child's — which is exact on this channel, and the old body's
    /// contacts are gone from the scene's own reports by the time the rebuild
    /// has run.
    ///
    /// The scene's handle at each of those phases is the number the recording
    /// read — `33554434`, `33554433`, `50331650` — so each rebuild's body lands
    /// where Pin9's does. What the welded compound does not reproduce bit for
    /// bit is the hit's depth and one component of its normal, which
    /// `compare_resize_rays` allows within `RESIZE_WELDED_ULPS` and
    /// `RESIZE_WELDED_NORMAL` and which the row leaves to the mesher compare.
    #[test]
    fn a_welded_hollow_rebuilds_its_root_and_answers_the_recorded_rays() {
        let _hold = hold_jolt();
        let recording = include_str!("../../../fixtures/jolt-record/resize-cells.txt");
        let fixture = resize_fixture(recording);
        let terrain =
            f32::from_bits(u32::from_str_radix(fixture_word(recording, "terrain"), 16).unwrap());
        let filter: u32 = fixture_word(recording, "filter").parse().unwrap();
        assert_eq!(filter, QUERY_STATIC | QUERY_DYNAMIC);
        let config = ferroan_config::Config::parse(
            "[Startup]\nphysics = Jolt\n[Jolt]\nPhysicsStepRate = 0\n",
        )
        .expect("config");
        let physics = crate::Physics::start_unbudgeted(&config, 1.0 / 11.0).expect("thread");
        physics
            .set_scene_terrain(&level_map(terrain))
            .expect("terrain");

        let placed = fixture.placed("link");
        assert_eq!(placed.len(), 2, "the link case places a root and a child");
        assert_eq!(
            physics.sync_scene_prims(Vec::new(), placed).expect("sync"),
            2
        );
        physics.heartbeat(1.0 / 11.0).expect("heartbeat");
        let resting_body =
            compare_resize_rays(&physics, &fixture, "link", "resting", filter, false);
        compare_resize_pose(&fixture, "link", "root");
        let resting = fixture.find("link", "resting", "root").expect("a read");
        let root = resting.handle;
        let touched = fixture
            .found_touch("link", "notched")
            .expect("a touch line");
        assert!(
            touched.land || !touched.ids.is_empty(),
            "the recording touched nothing once the compound had collided"
        );

        let resized = fixture.part("link", "resize").expect("the resize input");
        assert_eq!(
            physics.recook_scene_prims(vec![resized]).expect("recook"),
            1,
            "the scene holds the child"
        );
        physics.heartbeat(1.0 / 11.0).expect("heartbeat");
        let shrunk_body = compare_resize_rays(&physics, &fixture, "link", "shrunk", filter, false);
        let shrunk = fixture.find("link", "shrunk", "root").expect("a read");
        assert_ne!(shrunk.handle, root, "the compound was not rebuilt");
        let gone = physics.scene_contacts().expect("contacts");
        // Both sides of the disappearance, as the lone case carries them. The
        // recording reads this linkset touching from `shrunk` on — a body Jolt
        // has just created does not collide until the step after it — so the
        // scene must name the body that is there now; without that, the
        // negative assertion below would pass on an empty set and prove nothing
        // about the old body's manifolds.
        assert!(
            gone.iter()
                .any(|report| report.a == shrunk.handle || report.b == shrunk.handle),
            "the scene reported no contact for the rebuilt compound, so the old body's absence proves nothing: {gone:?}"
        );
        assert!(
            !gone
                .iter()
                .any(|report| report.a == root || report.b == root),
            "the rebuilt compound kept the old body's contact"
        );

        let reshaped = fixture.part("link", "reshape").expect("the reshape input");
        assert_eq!(
            physics.recook_scene_prims(vec![reshaped]).expect("recook"),
            1,
            "the scene holds the child"
        );
        physics.heartbeat(1.0 / 11.0).expect("heartbeat");
        let notched_body =
            compare_resize_rays(&physics, &fixture, "link", "notched", filter, false);
        let notched = fixture.find("link", "notched", "root").expect("a read");
        assert_ne!(
            notched.handle, shrunk.handle,
            "the shape change did not rebuild the compound again"
        );
        // One compound body answers every ray at a phase, and each change
        // replaces it — on both sides, and at every phase the scene's handle is
        // the recorded one, which `compare_resize_rays` compares as a number.
        // What is left here is that one body answers all of a phase's rays and
        // that no two phases share it.
        for (phase, body) in [
            ("resting", &resting_body),
            ("shrunk", &shrunk_body),
            ("notched", &notched_body),
        ] {
            assert_eq!(body.len(), 1, "link {phase}: {body:?}");
        }
        assert_ne!(
            resting_body[0], shrunk_body[0],
            "the compound was not rebuilt"
        );
        assert_ne!(
            shrunk_body[0], notched_body[0],
            "the shape change did not rebuild the compound again"
        );
        let recorded: std::collections::BTreeSet<u32> = ["resting", "shrunk", "notched"]
            .iter()
            .map(|phase| fixture.find("link", phase, "root").expect("a read").handle)
            .collect();
        assert_eq!(
            recorded.len(),
            3,
            "the recording kept one handle: {recorded:?}"
        );

        // The parent: a ray that answers on the compound names the root as its
        // body and the welded child as its struck child, and no ray may answer
        // with a child user data of 0 everywhere, or the compare would prove
        // nothing about the weld.
        let child_local = fixture.part("link", "hollow").expect("a child").local;
        let mut struck = 0;
        for ray in fixture.rays("link", "notched") {
            for hit in &ray.hits {
                if hit.child_user_data == child_local {
                    struck += 1;
                }
            }
        }
        assert!(
            struck > 0,
            "no ray named the welded child as its struck child"
        );
        let events: Vec<&str> = fixture
            .events
            .iter()
            .filter(|(case, _)| case == "link")
            .map(|(_, event)| event.as_str())
            .collect();
        assert!(
            events.contains(&"land start"),
            "the watch logged no land start: {events:?}"
        );
    }

    /// Q137: the compound root is the part that changes. `Rebuild`
    /// (`JoltPrim.cs` 962–984) sends a compound root to `RecookLinkedShape`
    /// (494–509) exactly as it sends a welded child, so the root's own shape is
    /// re-cooked, its old handle released and the root marked, and
    /// `RebuildCompoundNow` (2070–2142) replaces its body at the top of the next
    /// simulate with one compound of the root and every part it holds. The
    /// recording's third case places a hollow root with two plain children and
    /// changes the *root's* `Size` and then its `Shape`. The children are never
    /// edited, and the east one answers a ray of its own at all four phases,
    /// which is what says the rebuild carries both and not only the part that
    /// changed; the root's own cells are what the middle and notch rays read,
    /// the middle closing and the notch opening when its `Shape` becomes the cut
    /// box.
    #[test]
    fn a_recooking_the_compound_root_keeps_every_child() {
        let _hold = hold_jolt();
        let recording = include_str!("../../../fixtures/jolt-record/resize-cells.txt");
        let fixture = resize_fixture(recording);
        let terrain =
            f32::from_bits(u32::from_str_radix(fixture_word(recording, "terrain"), 16).unwrap());
        let filter: u32 = fixture_word(recording, "filter").parse().unwrap();
        assert_eq!(filter, QUERY_STATIC | QUERY_DYNAMIC);
        let config = ferroan_config::Config::parse(
            "[Startup]\nphysics = Jolt\n[Jolt]\nPhysicsStepRate = 0\n",
        )
        .expect("config");
        let physics = crate::Physics::start_unbudgeted(&config, 1.0 / 11.0).expect("thread");
        physics
            .set_scene_terrain(&level_map(terrain))
            .expect("terrain");

        let placed = fixture.placed("linkroot");
        assert_eq!(
            placed.len(),
            3,
            "the linkroot case places a root and two children"
        );
        assert_eq!(
            physics.sync_scene_prims(Vec::new(), placed).expect("sync"),
            3
        );
        // As in the link case the `placed` phase is not comparable: the harness
        // reads it before its first simulate, while the children still have
        // bodies of their own, and the scene welds at the next heartbeat's
        // drain, before that heartbeat's rays.
        physics.heartbeat(1.0 / 11.0).expect("heartbeat");
        let resting_body =
            compare_resize_rays(&physics, &fixture, "linkroot", "resting", filter, false);
        for which in ["root", "west", "east"] {
            compare_resize_pose(&fixture, "linkroot", which);
        }
        let root = fixture
            .find("linkroot", "resting", "root")
            .expect("a read")
            .handle;

        // The root's own size change: `RecookLinkedShape` on the root's shape and
        // a rebuild of the compound it holds, which replaces the root's body.
        let resized = fixture
            .part("linkroot", "resize")
            .expect("the resize input");
        assert_eq!(
            physics.recook_scene_prims(vec![resized]).expect("recook"),
            1,
            "the scene holds the root"
        );
        physics.heartbeat(1.0 / 11.0).expect("heartbeat");
        let shrunk_body =
            compare_resize_rays(&physics, &fixture, "linkroot", "shrunk", filter, false);
        let shrunk = fixture
            .find("linkroot", "shrunk", "root")
            .expect("a read")
            .handle;
        assert_ne!(
            shrunk, root,
            "the root's size change did not rebuild the compound"
        );
        // No contact assertion here, and the recording's watch log is empty for
        // the same reason: this linkset is weightless and rests exactly on the
        // terrain, and the root's resize lifts its bottom off it, so nothing was
        // reported touching in the four beats and a check that the old body's
        // contacts are gone would pass on an empty set and prove nothing. The
        // removal is the witness, as it is the link case's: the handle below is
        // replaced, which is `RecookLinkedShape` marking the root and
        // `RebuildCompoundNow` replacing its body.

        // The root's own shape change, which replaces its cells: the recording's
        // middle ray closes on the cut box and its notch ray misses down the wedge
        // it removes, and `compare_resize_rays` compares both spans above.
        let reshaped = fixture
            .part("linkroot", "reshape")
            .expect("the reshape input");
        assert_eq!(
            physics.recook_scene_prims(vec![reshaped]).expect("recook"),
            1,
            "the scene holds the root"
        );
        physics.heartbeat(1.0 / 11.0).expect("heartbeat");
        let notched_body =
            compare_resize_rays(&physics, &fixture, "linkroot", "notched", filter, false);
        let notched_struck =
            scene_struck_children(&physics, &fixture, "linkroot", "notched", filter);
        let notched = fixture
            .find("linkroot", "notched", "root")
            .expect("a read")
            .handle;
        assert_ne!(
            notched, shrunk,
            "the root's shape change did not rebuild the compound again"
        );
        // One compound body answers every ray at a phase, and each change
        // replaces it.
        for (phase, body) in [
            ("resting", &resting_body),
            ("shrunk", &shrunk_body),
            ("notched", &notched_body),
        ] {
            assert_eq!(body.len(), 1, "linkroot {phase}: {body:?}");
        }
        assert_ne!(
            resting_body[0], shrunk_body[0],
            "the compound was not rebuilt"
        );
        assert_ne!(
            shrunk_body[0], notched_body[0],
            "the root's shape change did not rebuild the compound again"
        );

        // Both children are still in the compound the root's rebuilds make, and
        // the east one — the part that is never edited — is named as its struck
        // child on the one body that answers. No hit names a part the linkset
        // does not hold. The named set is the scene's own struck-child words at
        // the notched phase, captured above.
        let east = fixture
            .part("linkroot", "east")
            .expect("the east child")
            .local;
        let west = fixture
            .part("linkroot", "west")
            .expect("the west child")
            .local;
        let own = fixture.part("linkroot", "root").expect("the root").local;
        let mut named = notched_struck;
        named.sort_unstable();
        named.dedup();
        let mut want = vec![own, west, east];
        want.sort_unstable();
        assert_eq!(
            named, want,
            "the compound the root's rebuilds make does not carry every part"
        );
    }

    /// Q137's fix round (review-l2-20261209-154128): a re-cook carries the new
    /// axis correction. The recording's fourth case welds a plain 1 x 1 x 2 box
    /// child under a plain box root and changes the child's `Shape` to a
    /// cylinder and back to a box. The cylinder is the one shape the pin cooks
    /// with an axis correction (`JoltScene.cs` 1253–1259: +90 degrees about X,
    /// because Jolt's cylinder axis is Y while an SL cylinder's is Z), and
    /// `Rebuild` (972) and `RecookLinkedShape` (502) both run
    /// `CookOwnShape(out _axisCorrection, ...)`: the next `RebuildCompoundNow`
    /// places the child with `c.BodyOrientationOf(c._orientation)` (2119), and
    /// the drain undoes the same correction (693). A re-cook that kept the old
    /// correction would place the cylinder in the compound along Jolt's Y axis,
    /// a quarter turn off, and the recording witnesses the difference: `cap`
    /// and `wall` answer at the box top's height for the upright cylinder and
    /// half a metre and 0.7 metres under it for a lying one, and `flank`
    /// answers at the cylinder's round shoulder — 0.2 m inside the box's flat
    /// face — and a whole metre outside the face for a lying one. The scene
    /// answers the recording's four rays at every welded phase, both changes
    /// replace the one compound body, and the child's cook label moves box,
    /// cylinder, box as the recording read it.
    #[test]
    fn a_welded_child_recooking_to_a_cylinder_stands_on_its_own_axis() {
        let _hold = hold_jolt();
        let recording = include_str!("../../../fixtures/jolt-record/resize-cells.txt");
        let fixture = resize_fixture(recording);
        let terrain =
            f32::from_bits(u32::from_str_radix(fixture_word(recording, "terrain"), 16).unwrap());
        let filter: u32 = fixture_word(recording, "filter").parse().unwrap();
        assert_eq!(filter, QUERY_STATIC | QUERY_DYNAMIC);
        let config = ferroan_config::Config::parse(
            "[Startup]\nphysics = Jolt\n[Jolt]\nPhysicsStepRate = 0\n",
        )
        .expect("config");
        let physics = crate::Physics::start_unbudgeted(&config, 1.0 / 11.0).expect("thread");
        physics
            .set_scene_terrain(&level_map(terrain))
            .expect("terrain");

        let placed = fixture.placed("cyl");
        assert_eq!(placed.len(), 2, "the cyl case places a root and a child");
        assert_eq!(
            physics.sync_scene_prims(Vec::new(), placed).expect("sync"),
            2
        );
        physics.heartbeat(1.0 / 11.0).expect("heartbeat");
        let resting_body = compare_resize_rays(&physics, &fixture, "cyl", "resting", filter, false);
        let resting_d = scene_first_distances(&physics, &fixture, "cyl", "resting", filter);
        compare_resize_pose(&fixture, "cyl", "child");
        let resting = fixture.find("cyl", "resting", "root").expect("a read");

        let reshaped = fixture.part("cyl", "reshape").expect("the reshape input");
        assert_eq!(
            physics.recook_scene_prims(vec![reshaped]).expect("recook"),
            1,
            "the scene holds the child"
        );
        physics.heartbeat(1.0 / 11.0).expect("heartbeat");
        let cyl_body = compare_resize_rays(&physics, &fixture, "cyl", "cyl", filter, false);
        let cyl_d = scene_first_distances(&physics, &fixture, "cyl", "cyl", filter);
        let cyl_struck = scene_struck_children(&physics, &fixture, "cyl", "cyl", filter);
        let cyl = fixture.find("cyl", "cyl", "root").expect("a read");
        assert_ne!(cyl.handle, resting.handle, "the compound was not rebuilt");

        let back = fixture.part("cyl", "boxback").expect("the change back");
        assert_eq!(
            physics.recook_scene_prims(vec![back]).expect("recook"),
            1,
            "the scene holds the child"
        );
        physics.heartbeat(1.0 / 11.0).expect("heartbeat");
        let boxed_body = compare_resize_rays(&physics, &fixture, "cyl", "boxed", filter, false);
        let boxed_d = scene_first_distances(&physics, &fixture, "cyl", "boxed", filter);
        let boxed = fixture.find("cyl", "boxed", "root").expect("a read");
        assert_ne!(
            boxed.handle, cyl.handle,
            "the change back did not rebuild the compound"
        );

        // One compound body answers every ray at a phase, and each change
        // replaces it: the scene's handle is the recorded one, which
        // `compare_resize_rays` compares as a number, and no two phases share
        // it.
        for (phase, body) in [
            ("resting", &resting_body),
            ("cyl", &cyl_body),
            ("boxed", &boxed_body),
        ] {
            assert_eq!(body.len(), 1, "cyl {phase}: {body:?}");
        }
        assert_ne!(resting_body[0], cyl_body[0], "the compound was not rebuilt");
        assert_ne!(
            cyl_body[0], boxed_body[0],
            "the change back did not rebuild the compound"
        );

        // The child's own cook moved the way the recording read it: the box,
        // the cylinder fast path, the box again.
        assert_eq!(
            fixture
                .find("cyl", "resting", "child")
                .expect("a read")
                .kind,
            "box"
        );
        assert_eq!(
            fixture.find("cyl", "cyl", "child").expect("a read").kind,
            "cylinder"
        );
        assert_eq!(
            fixture.find("cyl", "boxed", "child").expect("a read").kind,
            "box"
        );

        // The rays that tell the upright cylinder from a lying one, read off
        // the scene's own answers: each phase's distances were captured while
        // the scene stood in that phase, because a later phase's cast reads the
        // geometry the rebuilds already replaced. `cap` and `wall` answer where
        // the box's top answered — a cylinder placed without its correction
        // answers half a metre and 0.7 metres under it — and `flank` answers at
        // the round shoulder 0.2 m inside the box's face and comes back to the
        // face with the box. The scene's words carry the compound's own round
        // trip, as `compare_resize_rays` states above: the recording's box top
        // answers one ULP under the cylinder's cap (distance `41B80001` and
        // point `41D7FFFF` where the cap reads `41B80000` and `41D80000`), the
        // same engine round trip `RESIZE_WELDED_ULPS` states, and the
        // differences that tell the two placements apart are two to four
        // orders of magnitude above it.
        let at = |distances: &[(String, f32)], ray: &str| {
            distances
                .iter()
                .find(|(name, _)| name == ray)
                .map(|(_, value)| *value)
                .expect(ray)
        };
        let near = |a: f32, b: f32| (a - b).abs() <= 1e-4;
        assert!(
            near(at(&resting_d, "cap"), at(&cyl_d, "cap")),
            "the re-cooked cylinder's cap did not answer where the box's top did"
        );
        assert!(
            near(at(&cyl_d, "cap"), at(&boxed_d, "cap")),
            "the change back did not restore the box's top"
        );
        assert!(
            near(at(&resting_d, "cap"), at(&cyl_d, "wall")),
            "the wall ray did not answer the cylinder's cap"
        );
        assert!(
            !near(at(&resting_d, "flank"), at(&cyl_d, "flank")),
            "the flank ray did not read the cylinder's round shoulder"
        );
        assert!(
            near(at(&resting_d, "flank"), at(&boxed_d, "flank")),
            "the change back did not restore the box's face"
        );

        // From `resting` on the compound answers for the child, and each of the
        // child's three rays names it as the struck child of the one body — the
        // scene's own struck-child words, captured at the `cyl` phase above.
        let child_local = fixture.part("cyl", "child").expect("a child").local;
        let struck = cyl_struck
            .iter()
            .filter(|named| **named == child_local)
            .count();
        assert_eq!(
            struck, 3,
            "the child's rays did not all name it as the struck child"
        );
    }

    /// Q137 fix round: the compound root's branch of the same fix. The case
    /// above re-cooks a welded child; this one re-cooks the compound root
    /// itself, whose re-cook is `RecookLinkedShape` on the root's own shape
    /// (`JoltPrim.cs` 962-984, 494-509) and whose new body
    /// `CreateBodyInternal` gives `BodyOrientationOf(_orientation)` (572).
    /// The rebuild's geometry is the only observable there: the readout answers
    /// the prim rotation whether the correction is new or stale, because the
    /// rebuild bakes the correction into the body it creates and the drain
    /// undoes it (693) either way. The recording's root is the same 1 x 1 x 2
    /// box as the welded case's child, so the same three readings tell the
    /// upright cylinder from a lying one, and the sibling ray names the
    /// untouched child the rebuilt compound carries.
    #[test]
    fn a_recooking_a_compound_root_to_a_cylinder_stands_it_on_its_own_axis() {
        let _hold = hold_jolt();
        let recording = include_str!("../../../fixtures/jolt-record/resize-cells.txt");
        let fixture = resize_fixture(recording);
        let terrain =
            f32::from_bits(u32::from_str_radix(fixture_word(recording, "terrain"), 16).unwrap());
        let filter: u32 = fixture_word(recording, "filter").parse().unwrap();
        assert_eq!(filter, QUERY_STATIC | QUERY_DYNAMIC);
        let config = ferroan_config::Config::parse(
            "[Startup]\nphysics = Jolt\n[Jolt]\nPhysicsStepRate = 0\n",
        )
        .expect("config");
        let physics = crate::Physics::start_unbudgeted(&config, 1.0 / 11.0).expect("thread");
        physics
            .set_scene_terrain(&level_map(terrain))
            .expect("terrain");

        let placed = fixture.placed("cylroot");
        assert_eq!(
            placed.len(),
            2,
            "the cylroot case places a root and a child"
        );
        assert_eq!(
            physics.sync_scene_prims(Vec::new(), placed).expect("sync"),
            2
        );
        physics.heartbeat(1.0 / 11.0).expect("heartbeat");
        let resting_body =
            compare_resize_rays(&physics, &fixture, "cylroot", "resting", filter, false);
        let resting_d = scene_first_distances(&physics, &fixture, "cylroot", "resting", filter);
        compare_resize_pose(&fixture, "cylroot", "root");
        compare_resize_pose(&fixture, "cylroot", "child");
        let resting = fixture.find("cylroot", "resting", "root").expect("a read");

        let reshaped = fixture
            .part("cylroot", "reshape")
            .expect("the reshape input");
        assert_eq!(
            physics.recook_scene_prims(vec![reshaped]).expect("recook"),
            1,
            "the scene holds the root"
        );
        physics.heartbeat(1.0 / 11.0).expect("heartbeat");
        let cyl_body = compare_resize_rays(&physics, &fixture, "cylroot", "cyl", filter, false);
        let cyl_d = scene_first_distances(&physics, &fixture, "cylroot", "cyl", filter);
        let cyl_struck = scene_struck_children(&physics, &fixture, "cylroot", "cyl", filter);
        let cyl = fixture.find("cylroot", "cyl", "root").expect("a read");
        assert_ne!(cyl.handle, resting.handle, "the compound was not rebuilt");

        let back = fixture.part("cylroot", "boxback").expect("the change back");
        assert_eq!(
            physics.recook_scene_prims(vec![back]).expect("recook"),
            1,
            "the scene holds the root"
        );
        physics.heartbeat(1.0 / 11.0).expect("heartbeat");
        let boxed_body = compare_resize_rays(&physics, &fixture, "cylroot", "boxed", filter, false);
        let boxed_d = scene_first_distances(&physics, &fixture, "cylroot", "boxed", filter);
        let boxed = fixture.find("cylroot", "boxed", "root").expect("a read");
        assert_ne!(
            boxed.handle, cyl.handle,
            "the change back did not rebuild the compound"
        );

        // One compound body answers every ray at a phase, and each change
        // replaces it, as in the welded case.
        for (phase, body) in [
            ("resting", &resting_body),
            ("cyl", &cyl_body),
            ("boxed", &boxed_body),
        ] {
            assert_eq!(body.len(), 1, "cylroot {phase}: {body:?}");
        }
        assert_ne!(resting_body[0], cyl_body[0], "the compound was not rebuilt");
        assert_ne!(
            cyl_body[0], boxed_body[0],
            "the change back did not rebuild the compound"
        );

        // The root's own cook moved the way the recording read it, and the
        // witness child's never did.
        assert_eq!(
            fixture
                .find("cylroot", "resting", "root")
                .expect("a read")
                .kind,
            "box"
        );
        assert_eq!(
            fixture.find("cylroot", "cyl", "root").expect("a read").kind,
            "cylinder"
        );
        assert_eq!(
            fixture
                .find("cylroot", "boxed", "root")
                .expect("a read")
                .kind,
            "box"
        );
        for phase in ["placed", "resting", "cyl", "boxed"] {
            assert_eq!(
                fixture
                    .find("cylroot", phase, "child")
                    .expect("a read")
                    .kind,
                "box",
                "cylroot {phase}: the witness child's cook moved"
            );
        }

        // The same readings as the welded case, on the scene's own numbers,
        // captured while the scene stood in each phase: `cap` and `wall` answer
        // where the box's top answered, `flank` reads the cylinder's round
        // shoulder 0.2 m inside the box's face and comes back to it, and the
        // compound's own round trip — one ULP, the band `RESIZE_WELDED_ULPS`
        // states — stays two orders of magnitude under the differences that
        // tell the placements apart.
        let at = |distances: &[(String, f32)], ray: &str| {
            distances
                .iter()
                .find(|(name, _)| name == ray)
                .map(|(_, value)| *value)
                .expect(ray)
        };
        let near = |a: f32, b: f32| (a - b).abs() <= 1e-4;
        assert!(
            near(at(&resting_d, "cap"), at(&cyl_d, "cap")),
            "the re-cooked root's cylinder did not answer where the box's top did"
        );
        assert!(
            near(at(&cyl_d, "cap"), at(&boxed_d, "cap")),
            "the change back did not restore the box's top"
        );
        assert!(
            near(at(&resting_d, "cap"), at(&cyl_d, "wall")),
            "the wall ray did not answer the cylinder's cap"
        );
        assert!(
            !near(at(&resting_d, "flank"), at(&cyl_d, "flank")),
            "the flank ray did not read the cylinder's round shoulder"
        );
        assert!(
            near(at(&resting_d, "flank"), at(&boxed_d, "flank")),
            "the change back did not restore the box's face"
        );

        // From `resting` on the compound answers for the root's geometry, and
        // each of its three rays names the root as the struck child; the
        // sibling ray names the untouched child instead — the scene's own
        // struck-child words, captured at the `cyl` phase above.
        let root_local = fixture.part("cylroot", "root").expect("a root").local;
        let child_local = fixture.part("cylroot", "child").expect("a child").local;
        let struck = cyl_struck
            .iter()
            .filter(|named| **named == root_local)
            .count();
        let sibling = cyl_struck
            .iter()
            .filter(|named| **named == child_local)
            .count();
        assert_eq!(
            (struck, sibling),
            (3, 1),
            "the root's rays did not name it as the struck child and the sibling did not name the child"
        );
    }

    /// Q137 fix round: the lone part's branch of the fix. `Rebuild`'s lone
    /// branch (972-978) swaps the shape on the body with `recomputeMass:
    /// false`, so the body keeps its transform and the correction moves no
    /// body here — but the pin's drain then writes
    /// `_orientation = Conjugate(_axisCorrection) × s.Orientation` (693) from
    /// the NEW `_axisCorrection`, and the readout undoes it from the entry's
    /// copy. The recording's state lines carry no rotation, so this witness is
    /// the pin's own formula on the pin's own bits: the correction
    /// `CookPrimShape` (1253-1259) stores for a cylinder is
    /// `3F3504F3 00000000 00000000 3F3504F3` — the word `linkset-cyl.txt`
    /// records on a placed cylinder's actor — and undoing it from the identity
    /// body rotation an unwelded box leaves answers
    /// `BF3504F3 00000000 00000000 3F3504F3`, a quarter turn off the identity
    /// a stale correction reads. The entry's weld copy carries the same
    /// correction for the pending readout and the delink carry; the recording's
    /// cylinder case witnesses the weld path's geometry on a welded part.
    #[test]
    fn a_lone_part_recooking_to_a_cylinder_reads_the_correction_undone() {
        let _hold = hold_jolt();
        let config = ferroan_config::Config::parse(
            "[Startup]\nphysics = Jolt\n[Jolt]\nPhysicsStepRate = 0\n",
        )
        .expect("config");
        let physics = crate::Physics::start_unbudgeted(&config, 1.0 / 11.0).expect("thread");
        physics
            .set_scene_terrain(&level_map(25.0))
            .expect("terrain");

        let part = |shape: crate::AnalyticShape| ScenePrim {
            local: 7702,
            shape: crate::ScenePrimShape::Analytic(shape),
            position: [64.5, 64.5, 40.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            sensor: false,
            phantom: false,
            physical: true,
            convex: false,
            dynamics: Some(crate::PrimDynamics {
                density: 1000.0,
                gravity_modifier: 0.0,
                buoyancy: 0.0,
            }),
            link_root: 7702,
            friction: 0.6,
            restitution: 0.5,
        };
        assert_eq!(
            physics
                .sync_scene_prims(
                    Vec::new(),
                    vec![part(crate::AnalyticShape::Box {
                        half: [0.5, 0.5, 0.5]
                    })]
                )
                .expect("sync"),
            1
        );
        // One heartbeat activates the body, so the readout answers the body's
        // own state with the correction undone, as the drain leaves it: the
        // identity the box was created with.
        physics.heartbeat(1.0 / 11.0).expect("heartbeat");
        let before = physics.scene_prim_state(7702).expect("read").expect("held");
        assert_eq!(
            before.rotation,
            [0.0, 0.0, 0.0, 1.0],
            "the placed box's readout was not the identity it was created with"
        );

        // The cylinder's own correction: the bits the pin's `CookPrimShape`
        // (1253-1259) stores and the `linkset-cyl` recording carries.
        let s = f32::from_bits(0x3F35_04F3);
        assert_eq!(
            physics
                .recook_scene_prims(vec![part(crate::AnalyticShape::Cylinder {
                    half_height: 0.5,
                    radius: 0.5,
                    axis: [s, 0.0, 0.0, s],
                })])
                .expect("recook"),
            1,
            "the lone part was not re-cooked"
        );
        physics.heartbeat(1.0 / 11.0).expect("heartbeat");
        let after = physics.scene_prim_state(7702).expect("read").expect("held");
        // The body kept its transform, so the readout is the correction undone
        // on the identity: a quarter turn about X. A stale correction reads
        // the identity back, seven tenths away on every telling component.
        assert!(
            (after.rotation[0] + s).abs() <= 1e-6
                && after.rotation[1].abs() <= 1e-6
                && after.rotation[2].abs() <= 1e-6
                && (after.rotation[3] - s).abs() <= 1e-6,
            "the lone part's readout did not undo the cylinder's correction: {:?}",
            after.rotation
        );
    }

    /// Q137 merge round: a resized welded child's next rebuild re-cooks at the
    /// new size, not the stored one. The geometry is both recordings' own:
    /// `fixtures/jolt-record/linkset-cells.txt` places a 1 m uncut box of
    /// density 1000 at (64.5, 176.5, 40) and a 2 m cut box (ProfileBegin
    /// 9375) of density 500 at (67, 176.5, 40), and `fixtures/jolt-record/
    /// resize-cells.txt`'s notched case cooks the same cut box at 1 m × 1 m ×
    /// 0.5 m as two hulls with its side ray answering on the west face at the
    /// centre height. The flow is the production one: placed, welded by the
    /// first drain, resized through `recook_scene_prims`, rebuilt by the
    /// second drain, and read by a ray.
    ///
    /// The child's density differs from the root's, so the weld's re-cook
    /// gives it its own cells (`MakeShapePrivate` 372–397, `CookOwnShape`
    /// 409–427) — the path that cooks from the stored `WeldPart.profile` at
    /// the stored size. The resize's re-cook swaps the child's shape for the
    /// new scaled record and carries the new profile with it, as the pin's
    /// `Size` setter leaves the new `_size` before `Rebuild` (`JoltPrim.cs`
    /// 1141–1153); a stored pair that kept the old size would have this
    /// rebuild re-cook the child's cells at 2 m and put the west face back
    /// where the resize took it from, which is what the last assertion reads.
    /// The root is the analytic fast path and never takes the re-cook, so its
    /// face is the control that moved nothing else.
    #[test]
    fn a_resized_welded_child_is_rebuilt_at_its_new_size() {
        let _hold = hold_jolt();
        let config = ferroan_config::Config::parse(
            "[Startup]\nphysics = Jolt\n[Jolt]\nPhysicsStepRate = 0\n",
        )
        .expect("config");
        let physics = crate::Physics::start_unbudgeted(&config, 1.0 / 11.0).expect("thread");
        physics
            .set_scene_terrain(&level_map(25.0))
            .expect("terrain");
        // Static | Dynamic, as both recordings cast: the terrain stays out, so
        // a ray answers on the linkset and not on the ground under it.
        let filter: u32 = QUERY_STATIC | QUERY_DYNAMIC;
        let root = 7811;
        let child = 7812;
        // The recording's cut box: the profile its `shape` line carries, at
        // the size given, at the recording's child place.
        let cut_box = |size: [f32; 3]| ScenePrim {
            local: child,
            shape: crate::ScenePrimShape::Profile(crate::ProfilePrim {
                profile_begin: 9375,
                profile_end: 0,
                path_begin: 0,
                path_end: 0,
                profile_curve: 1,
                path_curve: 16,
                profile_hollow: 0,
                path_scale_x: 100,
                path_scale_y: 100,
                path_shear_x: 0,
                path_shear_y: 0,
                path_twist: 0,
                path_twist_begin: 0,
                path_taper_x: 0,
                path_taper_y: 0,
                path_skew: 0,
                path_radius_offset: 0,
                path_revolutions: 0,
                size,
            }),
            position: [67.0, 176.5, 40.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            sensor: false,
            phantom: false,
            physical: true,
            convex: false,
            // Buoyancy 1 leaves each part at the place it was placed at, so
            // the ray reads the geometry and not a fall.
            dynamics: Some(crate::PrimDynamics {
                density: 500.0,
                gravity_modifier: 0.0,
                buoyancy: 1.0,
            }),
            link_root: root,
            friction: 0.6,
            restitution: 0.5,
        };
        assert_eq!(
            physics
                .sync_scene_prims(
                    Vec::new(),
                    vec![
                        ScenePrim {
                            local: root,
                            shape: crate::ScenePrimShape::Analytic(crate::AnalyticShape::Box {
                                half: [0.5; 3],
                            }),
                            position: [64.5, 176.5, 40.0],
                            rotation: [0.0, 0.0, 0.0, 1.0],
                            sensor: false,
                            phantom: false,
                            physical: true,
                            convex: false,
                            dynamics: Some(crate::PrimDynamics {
                                density: 1000.0,
                                gravity_modifier: 0.0,
                                buoyancy: 1.0,
                            }),
                            link_root: root,
                            friction: 0.6,
                            restitution: 0.5,
                        },
                        cut_box([2.0; 3]),
                    ],
                )
                .expect("sync"),
            2,
            "the linkset's two parts were not all placed"
        );
        // The first drain welds the child: the rebuild's re-cook gives the
        // child its own cells at 2 m, it may not share the root's density.
        physics.heartbeat(1.0 / 11.0).expect("heartbeat");
        let cast = || {
            physics
                .scene_rays([62.0, 176.5, 40.0], [1.0, 0.0, 0.0], 8.0, filter, 8)
                .expect("rays")
        };
        let west_face = |hits: &[crate::SceneRayHit], id: u32| {
            hits.iter()
                .find(|hit| hit.child_user_data == id)
                .map(|hit| hit.point[0])
        };
        let before = cast();
        let child_before = west_face(&before, child).expect("the placed child was not answered");
        let root_before = west_face(&before, root).expect("the placed root was not answered");

        // The child alone is shrunk to the resize recording's cut-box size,
        // which is what the frame hands back: only the part whose shape
        // changed.
        assert_eq!(
            physics
                .recook_scene_prims(vec![cut_box([1.0, 1.0, 0.5])])
                .expect("recook"),
            1,
            "the resized child was not re-cooked"
        );
        // The second drain rebuilds the dirty root, and the rebuild's re-cook
        // reads the child's stored profile at the size the resize left.
        physics.heartbeat(1.0 / 11.0).expect("heartbeat");
        let after = cast();
        let child_after = west_face(&after, child).expect("the re-cooked child was not answered");
        let root_after =
            west_face(&after, root).expect("the root was not answered after the rebuild");
        assert_eq!(
            root_before, root_after,
            "the resize moved the root's face in the compound"
        );
        // Every value below is what the scene reported for a ray the scene
        // cast. The one number the test brings is the half metre the input
        // took off the child's X half, which is the claim under test rather
        // than a position read back out of the geometry it placed.
        assert!(
            (child_after - child_before - 0.5).abs() < 1e-4,
            "the rebuild after the resize did not re-cook the child at its new size: {child_before} then {child_after}"
        );
    }

    /// Q143 (P3.12b): cells in a compound. The recording
    /// (`fixtures/jolt-record/linkset-cells.txt`) places a 1 m uncut box of
    /// density 1000 at (64.5, 176.5, 40) and a 2 m cut box (ProfileBegin
    /// 9375) of density 500 at (67, 176.5, 40), both physical with buoyancy
    /// 1 on the rate-0 harness, links the child to the root in Setup, and
    /// reads at the two heartbeats: the lone parts' states, counts, mass
    /// lines and shape densities before the weld, and after the first
    /// simulate's drain has welded them the welded states and counts, the
    /// shape densities the weld wrote, and five backend `RayCastAll` casts
    /// on the Static|Dynamic filter with the terrain out.
    ///
    /// Every state, count, shape density and hit is compared bit for bit,
    /// and the row's three closes are asserted on the numbers the Rust side
    /// read:
    /// - cells inside the compound: the welded counts (two bodies, four
    ///   shapes — the child's own shape stays registered inside the
    ///   compound), the child's shape density no longer the cook's default
    ///   and the root's still it;
    /// - scalar mass as distinct from whether the cut hole still
    ///   obstructs: the root's BodyMass is the two parts' own masses added
    ///   exactly (MassReadoutTests.cs 99-137) and more than the root's own,
    ///   while the ray down the child's notch and the gap ray between the
    ///   parts miss everything — the cells still leave the hole open inside
    ///   the compound;
    /// - parent and child identity: every hit names the root as the body's
    ///   user data, the root's own sub-shape answers the root as its child,
    ///   the child's cells answer the child, and the side ray crosses both
    ///   parts on one query with the distances increasing.
    ///
    /// A weld that skipped the density write leaves the child's shape
    /// density at the default and fails the shapedensity lines and the
    /// rule; one that hull-filled the notch fails the notch span and the
    /// rule; one that answered the body's user data for every struck child
    /// fails the identity lines; a compound that lost the child's cells
    /// fails the child-ne hit, the counts and the side ray.
    ///
    /// It also reads the two beats the recording names no line at: the
    /// deferred-link one, between the `link` and the drain, where both parts
    /// answer the shape the cook left them against beat 0's recorded
    /// densities and counts, and the `None` arm, on a local the scene never
    /// placed and one it removed through `UnlinkChild` (`JoltPrim.cs`
    /// 1003–1005, 2044–2055).
    ///
    /// The mass bits
    /// (`hulls`, `volume`, `factor`, `shapevol`) are the cook's own and are
    /// compared in `linkset_cells_mass_bits_match_the_recording` in
    /// `native/ellipsoid.rs`; the recording's `kind` labels are Pin9's own
    /// and are not reproduced.
    #[test]
    fn a_cells_linkset_keeps_its_hole_densities_and_identities() {
        let _hold = hold_jolt();
        let text = include_str!("../../../fixtures/jolt-record/linkset-cells.txt");

        /// One part's placement, as its `shape` line gives it.
        struct Placement {
            local: u32,
            prim: ScenePrim,
        }
        /// One part's actor readout at one beat.
        struct State {
            beat: usize,
            name: String,
            local: u32,
            body: bool,
            welded: bool,
            position: [f32; 3],
            rotation: [f32; 4],
            velocity: [f32; 3],
            angular: [f32; 3],
            mass: f32,
            body_mass: f32,
            center: [f32; 3],
        }
        /// One beat's `counts` line.
        struct Count {
            bodies: usize,
            shapes: usize,
        }
        /// One `shapedensity` readout: `GetShapeDensity` of the part's own
        /// shape at a beat.
        struct Density {
            local: u32,
            bits: u32,
        }
        /// One recorded hit.
        struct Hit {
            body: u32,
            user_data: u64,
            child_user_data: u32,
            distance_bits: u32,
            point: [u32; 3],
            normal: [u32; 3],
        }
        /// One ray and the answer the recording carries.
        struct Ray {
            name: String,
            origin: [f32; 3],
            direction: [f32; 3],
            length: f32,
            limit: usize,
            want: usize,
            hits: Vec<Hit>,
        }
        /// What a beat asked the scene to do, in the order it asked.
        enum Beat {
            State(State),
            Count(Count),
            Density(Density),
            Link { child: u32, root: u32 },
        }

        let hex = |word: &str| u32::from_str_radix(word, 16).expect("hex bits");
        let bits = |value: f32| value.to_bits();
        let words: Vec<Vec<&str>> = text.lines().map(|line| line.split(' ').collect()).collect();
        let field = |line: &[&str], name: &str| -> usize {
            line.iter()
                .position(|word| *word == name)
                .map(|index| index + 1)
                .unwrap_or_else(|| panic!("the line has no {name}: {line:?}"))
        };
        let triple = |line: &[&str], name: &str| -> [f32; 3] {
            let start = field(line, name);
            std::array::from_fn(|index| f32::from_bits(hex(line[start + index])))
        };
        let quad = |line: &[&str], name: &str| -> [f32; 4] {
            let start = field(line, name);
            std::array::from_fn(|index| f32::from_bits(hex(line[start + index])))
        };
        let value = |key: &str| -> String {
            words
                .iter()
                .find(|line| line.first().copied() == Some(key))
                .map(|line| line[1].to_owned())
                .unwrap_or_else(|| panic!("no {key} line"))
        };

        assert_eq!(value("format"), "1");
        assert_eq!(value("scenario"), "linkset-cells");
        assert_eq!(value("baseline"), "det-886e0886-linux-x64");
        let rate_hz: usize = value("rate_hz").parse().expect("rate");
        assert_eq!(rate_hz, 11);
        assert_eq!(value("physics_rate_hz"), "0");
        let heartbeats: usize = value("heartbeats").parse().expect("heartbeats");
        assert_eq!(heartbeats, 2);
        let terrain = f32::from_bits(hex(&value("terrain")));
        let filter: u32 = value("filter").parse().expect("filter");
        assert_eq!(filter, QUERY_STATIC | QUERY_DYNAMIC);

        let mut placements: Vec<Placement> = Vec::new();
        let mut beats: Vec<Vec<Beat>> = (0..heartbeats).map(|_| Vec::new()).collect();
        let mut rays: Vec<Ray> = Vec::new();
        let mut mass_lines = 0usize;
        for line in &words {
            match line.first().copied() {
                Some("shape") => {
                    // The kind decides the cook, as the pin's dispatch does
                    // (`CookPrimShape` 1228-1237, 1293-1310): the uncut box
                    // is the analytic fast path, the cut box the cells path.
                    let kind = line[field(line, "kind")];
                    let local: u32 = line[1].parse().expect("local");
                    let size = triple(line, "size");
                    let begin: u16 = line[field(line, "begin")].parse().expect("begin");
                    let end: u16 = line[field(line, "end")].parse().expect("end");
                    let hollow: u16 = line[field(line, "hollow")].parse().expect("hollow");
                    let shape = if kind == "box" {
                        assert_eq!((begin, end, hollow), (0, 0, 0), "the box is uncut");
                        ScenePrimShape::Analytic(crate::AnalyticShape::Box {
                            half: [size[0] * 0.5, size[1] * 0.5, size[2] * 0.5],
                        })
                    } else {
                        assert_eq!(kind, "cut-box", "the only other part is the cut box");
                        assert_eq!(begin, 9375, "the Q191 fixture's wedge");
                        ScenePrimShape::Profile(ProfilePrim {
                            profile_begin: begin,
                            profile_end: end,
                            path_begin: 0,
                            path_end: 0,
                            profile_curve: line[field(line, "profile")].parse().expect("profile"),
                            path_curve: line[field(line, "path")].parse().expect("path"),
                            profile_hollow: hollow,
                            path_scale_x: line[field(line, "scale")].parse().expect("scale x"),
                            path_scale_y: line[field(line, "scale") + 1].parse().expect("scale y"),
                            path_shear_x: 0,
                            path_shear_y: 0,
                            path_twist: 0,
                            path_twist_begin: 0,
                            path_taper_x: 0,
                            path_taper_y: 0,
                            path_skew: 0,
                            path_radius_offset: 0,
                            path_revolutions: 0,
                            size,
                        })
                    };
                    assert_eq!(line[field(line, "physical")], "1", "{local} is physical");
                    assert_eq!(
                        line[field(line, "buoyancy")],
                        "1",
                        "{local} holds its place"
                    );
                    placements.push(Placement {
                        local,
                        prim: ScenePrim {
                            local,
                            shape,
                            position: triple(line, "pos"),
                            rotation: quad(line, "rot"),
                            sensor: false,
                            phantom: false,
                            physical: true,
                            convex: line[field(line, "convex")] == "1",
                            // The material the recording read back from the
                            // harness's actor after its add.
                            dynamics: Some(PrimDynamics {
                                density: f32::from_bits(hex(line[field(line, "density")])),
                                gravity_modifier: f32::from_bits(hex(line[field(line, "gravity")])),
                                buoyancy: 1.0,
                            }),
                            // Each part is its own root until the `link`
                            // line joins them.
                            link_root: local,
                            friction: f32::from_bits(hex(line[field(line, "friction")])),
                            restitution: f32::from_bits(hex(line[field(line, "restitution")])),
                        },
                    });
                }
                Some("state") => {
                    let beat: usize = line[1].parse().expect("beat");
                    beats[beat].push(Beat::State(State {
                        beat,
                        name: line[2].to_owned(),
                        local: line[3].parse().expect("local"),
                        body: line[5] == "1",
                        welded: line[7] == "1",
                        position: triple(line, "pos"),
                        rotation: quad(line, "rot"),
                        velocity: triple(line, "vel"),
                        angular: triple(line, "ang"),
                        mass: f32::from_bits(hex(line[field(line, "mass")])),
                        body_mass: f32::from_bits(hex(line[field(line, "bodymass")])),
                        center: triple(line, "com"),
                    }));
                }
                Some("counts") => {
                    let beat: usize = line[1].parse().expect("beat");
                    beats[beat].push(Beat::Count(Count {
                        bodies: line[field(line, "bodies")].parse().expect("bodies"),
                        shapes: line[field(line, "shapes")].parse().expect("shapes"),
                    }));
                }
                // The cook's own bits: compared in the ellipsoid test above.
                Some("mass") => mass_lines += 1,
                Some("shapedensity") => {
                    let beat: usize = line[1].parse().expect("beat");
                    beats[beat].push(Beat::Density(Density {
                        local: line[2].parse().expect("local"),
                        bits: hex(line[3]),
                    }));
                }
                Some("link") => {
                    let beat: usize = line[1].parse().expect("beat");
                    beats[beat].push(Beat::Link {
                        child: line[2].parse().expect("child"),
                        root: line[3].parse().expect("root"),
                    });
                }
                Some("ray") => {
                    // ray <name> origin <3> dir <3> len <1>
                    rays.push(Ray {
                        name: line[1].to_owned(),
                        origin: triple(line, "origin"),
                        direction: triple(line, "dir"),
                        length: f32::from_bits(hex(line[11])),
                        limit: 0,
                        want: 0,
                        hits: Vec::new(),
                    });
                }
                Some("span") => {
                    let ray = rays.last_mut().expect("a span follows its ray");
                    ray.limit = line[1].parse().expect("span limit");
                    ray.want = line[2].parse().expect("span count");
                }
                Some("hit") => {
                    let ray = rays.last_mut().expect("a hit follows its ray");
                    ray.hits.push(Hit {
                        body: line[1].parse().expect("body"),
                        user_data: line[2].parse().expect("user data"),
                        child_user_data: line[3].parse().expect("child user data"),
                        distance_bits: hex(line[4]),
                        point: [hex(line[5]), hex(line[6]), hex(line[7])],
                        normal: [hex(line[8]), hex(line[9]), hex(line[10])],
                    });
                }
                _ => {}
            }
        }
        assert_eq!(placements.len(), 2, "the recording places two parts");
        assert_eq!(mass_lines, 4, "two mass lines per part, before and after");
        assert_eq!(rays.len(), 5, "the recording casts five rays");
        for ray in &rays {
            assert_eq!(
                ray.hits.len(),
                ray.want,
                "{}: the span and its hits agree",
                ray.name
            );
        }
        let root = placements[0].local;
        let child = placements[1].local;
        assert_ne!(root, child);

        let dt = 1.0 / rate_hz as f32;
        let config = ferroan_config::Config::parse(
            "[Startup]\nphysics = Jolt\n[Jolt]\nPhysicsStepRate = 0\n",
        )
        .expect("config");
        let physics = crate::Physics::start_unbudgeted(&config, dt).expect("thread");
        physics
            .set_scene_terrain(&level_map(terrain))
            .expect("terrain");
        let placed: Vec<ScenePrim> = placements.iter().map(|part| part.prim).collect();
        assert_eq!(
            physics.sync_scene_prims(Vec::new(), placed).expect("sync"),
            2
        );

        // Every mismatch is collected and reported once, so one run says all
        // of them (as the Q142 replay does).
        let mut wrong: Vec<String> = Vec::new();
        macro_rules! note {
            ($($arg:tt)*) => { wrong.push(format!($($arg)*)) };
        }
        // Component by component, on the bits: `!=` on an `f32` reports +0.0
        // and -0.0 equal, and this replay compares every number bit for bit.
        macro_rules! same {
            ($label:expr, $got:expr, $want:expr) => {{
                let got: [f32; 3] = $got;
                let want: [f32; 3] = $want;
                if [bits(got[0]), bits(got[1]), bits(got[2])]
                    != [bits(want[0]), bits(want[1]), bits(want[2])]
                {
                    note!(
                        "{}: got {:08X},{:08X},{:08X} want {:08X},{:08X},{:08X}",
                        $label,
                        bits(got[0]),
                        bits(got[1]),
                        bits(got[2]),
                        bits(want[0]),
                        bits(want[1]),
                        bits(want[2])
                    );
                }
            }};
        }

        // As `note!` and `same!`: a macro, not a closure, so the comparisons
        // borrow `wrong` as they go.
        macro_rules! check_state {
            ($recorded:expr) => {{
                let recorded = $recorded;
                let Some(state) = physics.scene_prim_state(recorded.local).expect("read") else {
                    note!(
                        "beat {} {}: local {} is not in the scene",
                        recorded.beat,
                        recorded.name,
                        recorded.local
                    );
                    continue;
                };
            let label = format!("beat {} {}", recorded.beat, recorded.name);
            if state.body != recorded.body {
                note!("{label} body: got {} want {}", state.body, recorded.body);
            }
            if state.welded != recorded.welded {
                note!("{label} welded: got {} want {}", state.welded, recorded.welded);
            }
            same!(format!("{label} pos"), state.position, recorded.position);
            if [
                bits(state.rotation[0]),
                bits(state.rotation[1]),
                bits(state.rotation[2]),
                bits(state.rotation[3]),
            ] != [
                bits(recorded.rotation[0]),
                bits(recorded.rotation[1]),
                bits(recorded.rotation[2]),
                bits(recorded.rotation[3]),
            ] {
                note!(
                    "{label} rot: got {:08X},{:08X},{:08X},{:08X} want {:08X},{:08X},{:08X},{:08X}",
                    bits(state.rotation[0]),
                    bits(state.rotation[1]),
                    bits(state.rotation[2]),
                    bits(state.rotation[3]),
                    bits(recorded.rotation[0]),
                    bits(recorded.rotation[1]),
                    bits(recorded.rotation[2]),
                    bits(recorded.rotation[3])
                );
            }
            same!(format!("{label} vel"), state.velocity, recorded.velocity);
            same!(format!("{label} ang"), state.angular, recorded.angular);
            if bits(state.mass) != bits(recorded.mass) {
                note!(
                    "{label} mass: got {:08X} ({}) want {:08X} ({})",
                    bits(state.mass),
                    state.mass,
                    bits(recorded.mass),
                    recorded.mass
                );
            }
            if bits(state.body_mass) != bits(recorded.body_mass) {
                note!(
                    "{label} bodymass: got {:08X} ({}) want {:08X} ({})",
                    bits(state.body_mass),
                    state.body_mass,
                    bits(recorded.body_mass),
                    recorded.body_mass
                );
            }
            same!(format!("{label} com"), state.center_of_mass, recorded.center);
            }};
        }

        // Setup placed the parts and read beat 0 before any simulate; the
        // `link` line is the membership change the first simulate's drain
        // answers with the weld.
        for event in &beats[0] {
            match event {
                Beat::State(recorded) => check_state!(recorded),
                Beat::Count(recorded) => {
                    let counts = physics.scene_counts().expect("counts");
                    if counts.bodies != recorded.bodies || counts.shapes != recorded.shapes {
                        note!(
                            "beat 0 counts: got bodies {} shapes {} want bodies {} shapes {}",
                            counts.bodies,
                            counts.shapes,
                            recorded.bodies,
                            recorded.shapes
                        );
                    }
                }
                Beat::Density(recorded) => {
                    let got = physics
                        .scene_shape_density(recorded.local)
                        .expect("density");
                    match got {
                        Some(density) if bits(density) == recorded.bits => {}
                        other => note!(
                            "beat 0 shapedensity {}: got {:08X} ({:?}) want {:08X}",
                            recorded.local,
                            other.map(bits).unwrap_or(0),
                            other,
                            recorded.bits
                        ),
                    }
                }
                Beat::Link { child, root } => {
                    if !physics.link_scene_prim(*child, *root).expect("link") {
                        note!("beat 0: the link was refused");
                    }
                }
            }
        }
        // The deferred-link beat, which the recording reads no line at. The
        // `link` just applied is `JoltPrim.link` (1993-1996) and `LinkChild`
        // (2028-2042): it records the membership and marks the root, and the
        // weld waits for the drain, so until then the child is still the part
        // it was placed as, with the body, the pose and the velocity it has.
        // Its shape is the one the cook left, so `GetShapeDensity`
        // (`JoltPhysicsBackend.cs` 2744-2756) answers what the recording read
        // for it at beat 0 — a scaled record over the unit cells takes no
        // density at all — the root's is still its one hull at the default,
        // and the live counts are still beat 0's, because the compound does
        // not exist yet. Every value below is a number the recording carries
        // at the beat either side of the window; what the window adds is the
        // accessor's own half of the contract, that a local the scene holds
        // answers some density rather than none.
        let density_at = |beat: usize, local: u32| -> Option<u32> {
            beats[beat].iter().find_map(|event| match event {
                Beat::Density(recorded) if recorded.local == local => Some(recorded.bits),
                _ => None,
            })
        };
        let counts_at = |beat: usize| -> Option<(usize, usize)> {
            beats[beat].iter().find_map(|event| match event {
                Beat::Count(recorded) => Some((recorded.bodies, recorded.shapes)),
                _ => None,
            })
        };
        for local in [root, child] {
            let Some(want) = density_at(0, local) else {
                note!("beat 0 recorded no shape density for {local}");
                continue;
            };
            let got = physics.scene_shape_density(local).expect("density");
            match got {
                Some(density) if bits(density) == want => {}
                other => note!(
                    "the deferred-link beat: {local} density got {:08X} ({other:?}) want {want:08X}",
                    other.map(bits).unwrap_or(0)
                ),
            }
        }
        if let Some((bodies, shapes)) = counts_at(0) {
            let counts = physics.scene_counts().expect("counts");
            if counts.bodies != bodies || counts.shapes != shapes {
                note!(
                    "the deferred-link beat counts: got bodies {} shapes {} want bodies {} shapes {}",
                    counts.bodies,
                    counts.shapes,
                    bodies,
                    shapes
                );
            }
        }
        // The first simulate: its drain welds the linkset and its step runs
        // (rate 0, buoyancy 1, so nothing moves).
        physics.heartbeat(f64::from(dt)).expect("heartbeat");

        // The recording read beat 1 in that simulate's input, after the
        // drain and the step, and cast its rays there.
        for event in &beats[1] {
            match event {
                Beat::State(recorded) => check_state!(recorded),
                Beat::Count(recorded) => {
                    let counts = physics.scene_counts().expect("counts");
                    if counts.bodies != recorded.bodies || counts.shapes != recorded.shapes {
                        note!(
                            "beat 1 counts: got bodies {} shapes {} want bodies {} shapes {}",
                            counts.bodies,
                            counts.shapes,
                            recorded.bodies,
                            recorded.shapes
                        );
                    }
                }
                Beat::Density(recorded) => {
                    let got = physics
                        .scene_shape_density(recorded.local)
                        .expect("density");
                    match got {
                        Some(density) if bits(density) == recorded.bits => {}
                        other => note!(
                            "beat 1 shapedensity {}: got {:08X} ({:?}) want {:08X}",
                            recorded.local,
                            other.map(bits).unwrap_or(0),
                            other,
                            recorded.bits
                        ),
                    }
                }
                Beat::Link { .. } => note!("beat 1: a second link was never asked for"),
            }
        }
        let mut live: Vec<(String, Vec<SceneRayHit>)> = Vec::new();
        for ray in &rays {
            let hits = physics
                .scene_rays(ray.origin, ray.direction, ray.length, filter, ray.limit)
                .expect("rays");
            if hits.len() != ray.want {
                note!("{}: span got {} want {}", ray.name, hits.len(), ray.want);
            }
            for (hit, want) in hits.iter().zip(&ray.hits) {
                if hit.body != want.body {
                    note!(
                        "{}: body handle {:08X} want {:08X}",
                        ray.name,
                        hit.body,
                        want.body
                    );
                }
                if hit.user_data != want.user_data {
                    note!(
                        "{}: user data {} want {}",
                        ray.name,
                        hit.user_data,
                        want.user_data
                    );
                }
                if hit.child_user_data != want.child_user_data {
                    note!(
                        "{}: child user data {} want {}",
                        ray.name,
                        hit.child_user_data,
                        want.child_user_data
                    );
                }
                if hit.distance.to_bits() != want.distance_bits {
                    note!(
                        "{}: distance {:08X} want {:08X}",
                        ray.name,
                        hit.distance.to_bits(),
                        want.distance_bits
                    );
                }
                if hit.point.map(f32::to_bits) != want.point {
                    note!("{name}: point", name = ray.name);
                }
                if hit.normal.map(f32::to_bits) != want.normal {
                    note!("{name}: normal", name = ray.name);
                }
            }
            live.push((ray.name.clone(), hits));
        }
        // The second simulate: the rate-0 scene is static, and the recording
        // ran it.
        physics.heartbeat(f64::from(dt)).expect("heartbeat");

        // The row's rules, on the numbers the Rust side read after the weld.
        let root_state = physics
            .scene_prim_state(root)
            .expect("read")
            .expect("the root is in the scene");
        let child_state = physics
            .scene_prim_state(child)
            .expect("read")
            .expect("the child is in the scene");
        // Scalar mass: the LinksetMass sum exactly (MassReadoutTests.cs
        // 99-137) and more than the root's own — the cut child's volume
        // entered it. The sum says nothing about whether its hole
        // obstructs; the rays below answer that.
        if bits(root_state.body_mass) != bits(root_state.mass + child_state.mass) {
            note!(
                "the root's BodyMass {:08X} is not the parts' sum {:08X}",
                bits(root_state.body_mass),
                bits(root_state.mass + child_state.mass)
            );
        }
        if root_state.body_mass <= root_state.mass {
            note!(
                "the weld's mass {:08X} is not more than the root's own {:08X}",
                bits(root_state.body_mass),
                bits(root_state.mass)
            );
        }
        // Cells inside the compound: the weld wrote the child's shape
        // density and left the root's at the cook's default.
        let root_density = physics.scene_shape_density(root).expect("density");
        let child_density = physics.scene_shape_density(child).expect("density");
        if child_density == Some(JOLT_SHAPE_DENSITY) {
            note!("the weld wrote no density onto the child's cells");
        }
        // A scaled record over the unit cells takes no density at all
        // (`GetShapeDensity`, `JoltPhysicsBackend.cs` 2744-2756), so a weld that
        // kept the shape it placed answers 0 here however the write went. The
        // part that may not share has to cook cells of its own first
        // (`MakeShapePrivate`, `JoltPrim.cs` 389-397).
        if child_density == Some(0.0) {
            note!("the child is still a scaled record, which takes no density");
        }
        if root_density != Some(JOLT_SHAPE_DENSITY) {
            note!("the root's shape density moved at the weld ({root_density:?})");
        }
        // Identity and obstruction, per ray.
        for (name, hits) in &live {
            for hit in hits {
                if hit.user_data != u64::from(root) {
                    note!(
                        "{name}: hit names body user data {}, want the root",
                        hit.user_data
                    );
                }
            }
            match name.as_str() {
                "root-top" => {
                    if hits.len() != 1 || hits[0].child_user_data != root {
                        note!(
                            "root-top: {} hits, child {:?}",
                            hits.len(),
                            hits.iter()
                                .map(|hit| hit.child_user_data)
                                .collect::<Vec<_>>()
                        );
                    }
                }
                "child-ne" => {
                    if hits.len() != 1 || hits[0].child_user_data != child {
                        note!(
                            "child-ne: {} hits, child {:?}",
                            hits.len(),
                            hits.iter()
                                .map(|hit| hit.child_user_data)
                                .collect::<Vec<_>>()
                        );
                    }
                }
                "child-notch" | "gap" => {
                    if !hits.is_empty() {
                        note!(
                            "{name}: {} hits; the hole must stay open inside the compound",
                            hits.len()
                        );
                    }
                }
                "side" => {
                    if hits.len() < 2 {
                        note!("side: {} hits", hits.len());
                    } else {
                        if hits[0].child_user_data != root {
                            note!(
                                "side's first hit names {}, want the root",
                                hits[0].child_user_data
                            );
                        }
                        for pair in hits.windows(2) {
                            if pair[1].child_user_data != child {
                                note!("side hit names {}, want the child", pair[1].child_user_data);
                            }
                            if pair[1].distance <= pair[0].distance {
                                note!("side hits are not in increasing distance order");
                            }
                        }
                    }
                }
                other => note!("unknown ray {other}"),
            }
        }
        // The accessor's other arm, through the real removal path.
        // `RemovePrim` on a welded child is `UnlinkChild` (`JoltPrim.cs`
        // 1003-1005 and 2044-2055): the part leaves its root's list, its shape
        // is released and the root is marked for a rebuild without it, so the
        // local then names nothing the scene holds. A local the scene never
        // placed names nothing either. Both must answer none rather than a
        // density, and neither may panic: the doc's "None for a local the
        // scene does not hold" is the whole of the accessor's contract, and the
        // re-cook the weld ran is what leaves the part it replaced behind.
        let never = physics.scene_shape_density(u32::MAX).expect("read");
        if never.is_some() {
            note!("a local the scene never placed answered a shape density");
        }
        physics
            .sync_scene_prims(vec![child], Vec::new())
            .expect("remove");
        let gone = physics.scene_shape_density(child).expect("read");
        if gone.is_some() {
            note!("a part the scene removed still answered a shape density");
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// Q192 (P3.72): one part of the `hull-fallback` recording — the scene
    /// prim the replay places, and the facts Pin9 read off its live actor
    /// after the add (`HullFallbackOracle.cs`): the `Build` verdict the
    /// mesher's rings give, the mass bits, factor, hull count and kind the
    /// actor carries, and the volume and created mass of the shape the
    /// backend cooked.
    struct FallbackPart {
        prim: ScenePrim,
        name: String,
        build_success: bool,
        build_cells: usize,
        hulls: u32,
        mass_volume_bits: u64,
        factor_bits: u32,
        kind: String,
        cook_points: usize,
        cook_volume_bits: u32,
        cook_mass_bits: u32,
    }

    /// Q192 (P3.72): one recorded ray and the answer Pin9's backend gave it.
    struct FallbackRay {
        name: String,
        origin: [f32; 3],
        direction: [f32; 3],
        length: f32,
        limit: usize,
        want: usize,
        /// Set when the recording answers the ray with a `span` line; a ray
        /// without one would cast at limit 0 and pass vacuously.
        span: bool,
        hits: Vec<FallbackHit>,
    }

    /// Q192 (P3.72): one recorded hit, field for field as the recording
    /// carries it.
    struct FallbackHit {
        body: u32,
        user_data: u64,
        child_user_data: u32,
        distance_bits: u32,
        point: [u32; 3],
        normal: [u32; 3],
    }

    /// The `hull-fallback` recording's four parts and twenty-nine rays. The
    /// parse refuses a part whose build, mass or cook line is missing and a
    /// ray without a span line, so a truncated recording fails here instead
    /// of comparing a shorter set vacuously.
    fn hull_fallback_recording() -> (Vec<FallbackPart>, Vec<FallbackRay>) {
        let recording = include_str!("../../../fixtures/jolt-record/hull-fallback.txt");
        let hex = |text: &str| u32::from_str_radix(text, 16).expect("hex bits");
        let mut parts: Vec<FallbackPart> = Vec::new();
        let mut rays: Vec<FallbackRay> = Vec::new();
        for line in recording.lines() {
            if let Some(rest) = line.strip_prefix("shape ") {
                let tokens: Vec<&str> = rest.split_whitespace().collect();
                let at = |name: &str| tokens.iter().position(|w| *w == name).expect(name) + 1;
                let u8_at = |name: &str| tokens[at(name)].parse().expect(name);
                let u16_at = |name: &str| tokens[at(name)].parse().expect(name);
                let i8_at = |name: &str| tokens[at(name)].parse().expect(name);
                let real = |name: &str| f32::from_bits(hex(tokens[at(name)]));
                let triple = |name: &str| {
                    [
                        f32::from_bits(hex(tokens[at(name)])),
                        f32::from_bits(hex(tokens[at(name) + 1])),
                        f32::from_bits(hex(tokens[at(name) + 2])),
                    ]
                };
                let local: u32 = tokens[0].parse().expect("local");
                assert_eq!(tokens[at("physical")], "1", "{local} is physical");
                assert_eq!(tokens[at("buoyancy")], "1", "{local} holds its place");
                assert_eq!(
                    tokens[at("convex")],
                    "0",
                    "{local} is of shape type PRIM, the cells route"
                );
                parts.push(FallbackPart {
                    prim: ScenePrim {
                        local,
                        shape: ScenePrimShape::Profile(ProfilePrim {
                            profile_begin: u16_at("begin"),
                            profile_end: u16_at("end"),
                            path_begin: u16_at("path_begin"),
                            path_end: u16_at("path_end"),
                            profile_curve: u8_at("profile"),
                            path_curve: u8_at("path"),
                            profile_hollow: u16_at("hollow"),
                            path_scale_x: u8_at("scale"),
                            path_scale_y: tokens[at("scale") + 1].parse().expect("scale y"),
                            path_shear_x: u8_at("shear"),
                            path_shear_y: tokens[at("shear") + 1].parse().expect("shear y"),
                            path_twist: i8_at("twist"),
                            path_twist_begin: tokens[at("twist") + 1].parse().expect("twist begin"),
                            path_taper_x: i8_at("taper"),
                            path_taper_y: tokens[at("taper") + 1].parse().expect("taper y"),
                            path_skew: i8_at("skew"),
                            path_radius_offset: i8_at("radius"),
                            path_revolutions: u8_at("rev"),
                            size: triple("size"),
                        }),
                        position: triple("pos"),
                        rotation: [
                            f32::from_bits(hex(tokens[at("rot")])),
                            f32::from_bits(hex(tokens[at("rot") + 1])),
                            f32::from_bits(hex(tokens[at("rot") + 2])),
                            f32::from_bits(hex(tokens[at("rot") + 3])),
                        ],
                        sensor: false,
                        phantom: false,
                        physical: true,
                        convex: false,
                        // The material and the rotation the recording read
                        // back from the harness's own actor after its add
                        // (`JoltPrim.cs` 1292, 1382, 1392, 1436; the
                        // Orientation property at 1066); buoyancy 1 is
                        // asserted above.
                        dynamics: Some(PrimDynamics {
                            density: real("density"),
                            gravity_modifier: real("gravity"),
                            buoyancy: 1.0,
                        }),
                        link_root: local,
                        friction: real("friction"),
                        restitution: real("restitution"),
                    },
                    name: tokens[at("kind")].to_owned(),
                    build_success: false,
                    build_cells: 0,
                    hulls: 0,
                    mass_volume_bits: 0,
                    factor_bits: 0,
                    kind: String::new(),
                    cook_points: 0,
                    cook_volume_bits: 0,
                    cook_mass_bits: 0,
                });
            } else if let Some(rest) = line.strip_prefix("build ") {
                let tokens: Vec<&str> = rest.split_whitespace().collect();
                let local: u32 = tokens[0].parse().expect("local");
                let part = parts
                    .iter_mut()
                    .find(|part| part.prim.local == local)
                    .expect("a shape line precedes the build");
                let success = tokens
                    .iter()
                    .position(|w| *w == "success")
                    .expect("success")
                    + 1;
                part.build_success = tokens[success] == "1";
                // The winning candidate's cells: the `cells` token after
                // `winner`, not the `cells_volume` that follows it.
                let winner = tokens.iter().position(|w| *w == "winner").expect("winner");
                part.build_cells = tokens[winner..]
                    .iter()
                    .position(|w| *w == "cells")
                    .map(|offset| tokens[winner + offset + 1].parse().expect("cells"))
                    .expect("the winning candidate carries its cells");
            } else if let Some(rest) = line.strip_prefix("mass ") {
                let tokens: Vec<&str> = rest.split_whitespace().collect();
                let local: u32 = tokens[0].parse().expect("local");
                let part = parts
                    .iter_mut()
                    .find(|part| part.prim.local == local)
                    .expect("a shape line precedes the mass");
                assert_eq!(tokens[1], "hulls");
                assert_eq!(tokens[3], "volume");
                assert_eq!(tokens[5], "factor");
                assert_eq!(tokens[7], "kind");
                part.hulls = tokens[2].parse().expect("hulls");
                part.mass_volume_bits = u64::from_str_radix(tokens[4], 16).expect("volume bits");
                part.factor_bits = hex(tokens[6]);
                part.kind = tokens[8..].join(" ");
            } else if let Some(rest) = line.strip_prefix("cook ") {
                let tokens: Vec<&str> = rest.split_whitespace().collect();
                let local: u32 = tokens[0].parse().expect("local");
                let part = parts
                    .iter_mut()
                    .find(|part| part.prim.local == local)
                    .expect("a shape line precedes the cook");
                assert_eq!(tokens[1], "points");
                assert_eq!(tokens[3], "volume");
                assert_eq!(tokens[5], "mass");
                part.cook_points = tokens[2].parse().expect("points");
                part.cook_volume_bits = hex(tokens[4]);
                part.cook_mass_bits = hex(tokens[6]);
            } else if let Some(rest) = line.strip_prefix("ray ") {
                let tokens: Vec<&str> = rest.split_whitespace().collect();
                let triple = |at: usize| {
                    [
                        f32::from_bits(hex(tokens[at])),
                        f32::from_bits(hex(tokens[at + 1])),
                        f32::from_bits(hex(tokens[at + 2])),
                    ]
                };
                // ray <name> origin <3 words> dir <3 words> len <word>
                rays.push(FallbackRay {
                    name: tokens[0].to_owned(),
                    origin: triple(2),
                    direction: triple(6),
                    length: f32::from_bits(hex(tokens[10])),
                    limit: 0,
                    want: 0,
                    span: false,
                    hits: Vec::new(),
                });
            } else if let Some(rest) = line.strip_prefix("span ") {
                let tokens: Vec<&str> = rest.split_whitespace().collect();
                let ray = rays.last_mut().expect("a span follows its ray");
                ray.limit = tokens[0].parse().expect("span limit");
                ray.want = tokens[1].parse().expect("span count");
                ray.span = true;
            } else if let Some(rest) = line.strip_prefix("hit ") {
                let tokens: Vec<&str> = rest.split_whitespace().collect();
                let ray = rays.last_mut().expect("a hit follows its ray");
                ray.hits.push(FallbackHit {
                    body: tokens[0].parse().expect("body"),
                    user_data: tokens[1].parse().expect("user data"),
                    child_user_data: tokens[2].parse().expect("child user data"),
                    distance_bits: hex(tokens[3]),
                    point: [hex(tokens[4]), hex(tokens[5]), hex(tokens[6])],
                    normal: [hex(tokens[7]), hex(tokens[8]), hex(tokens[9])],
                });
            }
        }
        assert_eq!(parts.len(), 4, "the recording has four parts");
        assert_eq!(rays.len(), 29, "the recording has twenty-nine rays");
        for part in &parts {
            assert!(
                part.build_success,
                "{}: the recorded build succeeded",
                part.name
            );
            assert!(part.build_cells > 0, "{}: the recorded cells", part.name);
            assert!(!part.kind.is_empty(), "{}: the recorded kind", part.name);
            assert!(part.cook_points > 0, "{}: the recorded points", part.name);
        }
        for ray in &rays {
            assert!(ray.span, "{}: the recording carries a span line", ray.name);
            assert_eq!(ray.hits.len(), ray.want, "{}: the recorded hits", ray.name);
        }
        (parts, rays)
    }

    /// Q192 (P3.72): the single hull a physical PRIM part keeps when its
    /// cells cook fails, and the cells control beside it — the scene's own
    /// cook, read back through the test-only [`RegionScene::prim_cook`]: the
    /// cooked shape's volume and the body's created mass, the joltc subtype
    /// and the hull count, the mirrors of `GetShapeVolume`, `GetBodyMass`,
    /// `ShapeKind` and `HullCount`. The recording
    /// (`HullFallbackOracle.cs`, hull-fallback.txt) places three one-metre
    /// convex prims whose `Build` wins one cell — the prism, the path-scaled
    /// box and the sheared box — and `CookPrimCells` refuses the one-cell
    /// set (`JoltScene.cs` 1907–1908), so each falls to the single hull of
    /// 1709–1712: kind "hull(mesher)", one hull, `_massVolume` 0; and the cut
    /// box, whose two cells cook, beside them as the cells route's control.
    /// The scene's cell counter moved once and no hull notice fired: the
    /// refusal is silent, as the recording's `cooked` and `notices` lines
    /// carry. A bounding-box fallback, a triangle mesh, an accepted one-cell
    /// "compound" or a skipped cells attempt each answer different bits
    /// here.
    #[test]
    fn the_fallback_hull_and_the_cells_control_match_the_recording() {
        let _hold = hold_jolt();
        let recording = include_str!("../../../fixtures/jolt-record/hull-fallback.txt");
        assert_eq!(fixture_word(recording, "scenario"), "hull-fallback");
        assert_eq!(
            fixture_word(recording, "physics_rate_hz"),
            "0",
            "the rate-0 harness the rays were cast on"
        );
        assert_eq!(fixture_word(recording, "lod"), "32", "the scene's MeshLod");
        assert_eq!(
            fixture_word(recording, "cooked"),
            "1",
            "only the cut box cooked cells"
        );
        assert_eq!(
            fixture_word(recording, "notices"),
            "0",
            "the one-cell refusal is silent"
        );
        let terrain = hex_f32(fixture_word(recording, "terrain"));
        let (parts, _rays) = hull_fallback_recording();
        // The recording's own tripwires: the three fallback parts are the
        // refused one-cell route, the cut box the cells route beside them.
        for part in &parts {
            if part.name == "cut-box" {
                assert_eq!(
                    part.build_cells, 2,
                    "{}: the control cooked cells",
                    part.name
                );
                assert_eq!(part.kind, "hulls(prim x2)", "{}: the cells kind", part.name);
                assert_eq!(part.hulls, 2, "{}: the hull count", part.name);
                assert_ne!(
                    part.mass_volume_bits, 0,
                    "{}: the cells weigh their mesh",
                    part.name
                );
            } else {
                assert_eq!(part.build_cells, 1, "{}: the build won one cell", part.name);
                assert_eq!(
                    part.kind, "hull(mesher)",
                    "{}: the fallback kind",
                    part.name
                );
                assert_eq!(part.hulls, 1, "{}: the one hull", part.name);
                assert_eq!(
                    part.mass_volume_bits, 0,
                    "{}: the fallback weighs nothing",
                    part.name
                );
                assert_eq!(
                    part.factor_bits, 0x3F800000,
                    "{}: the factor a zero weight leaves",
                    part.name
                );
            }
        }
        let prims: Vec<ScenePrim> = parts.iter().map(|part| part.prim).collect();
        let cooked = run_scene(move |scene| {
            scene.set_height_map(&level_map(terrain))?;
            assert_eq!(
                scene.sync_prims(&[], &prims),
                prims.len(),
                "every part is placed"
            );
            let mut out = Vec::new();
            for part in &prims {
                let cook = scene.prim_cook(part.local).expect("the placed part");
                out.push((part.local, cook));
            }
            Ok(out)
        });
        for (local, cook) in cooked {
            let part = parts
                .iter()
                .find(|part| part.prim.local == local)
                .expect("a recorded part");
            assert_eq!(
                cook.volume.to_bits(),
                part.cook_volume_bits,
                "{}: the cooked shape's volume",
                part.name
            );
            assert_eq!(
                cook.mass.to_bits(),
                part.cook_mass_bits,
                "{}: the mass the body was created with",
                part.name
            );
            assert_eq!(cook.hulls, part.hulls, "{}: the hull count", part.name);
            let want = if part.build_cells > 1 {
                oxijolt_sys::JPH_ShapeSubType_StaticCompound
            } else {
                oxijolt_sys::JPH_ShapeSubType_ConvexHull
            };
            assert_eq!(
                cook.sub_type, want,
                "{}: the shape Ferroan cooked",
                part.name
            );
        }
    }

    /// Q192 (P3.72): the fallback hulls' rays through the production worker —
    /// the same four parts placed through `Physics::sync_scene_prims` and
    /// answered by `Physics::scene_rays` on the Static | Dynamic filter, the
    /// worker's own production path, as P3.71's hole test does. The prism's
    /// four corner rays miss its hull where its bounding box would answer:
    /// the hull is the geometry the fallback cooked, not the part's box. The
    /// cut box's notch ray misses its cells, the hole Q191 recorded. Every
    /// span count and every hit field — the body handle included — is
    /// compared bit for bit.
    #[test]
    fn the_fallback_rays_match_the_recording() {
        let _hold = hold_jolt();
        let recording = include_str!("../../../fixtures/jolt-record/hull-fallback.txt");
        let terrain = hex_f32(fixture_word(recording, "terrain"));
        let filter: u32 = fixture_word(recording, "filter").parse().expect("filter");
        assert_eq!(filter, QUERY_STATIC | QUERY_DYNAMIC);
        let config = ferroan_config::Config::parse(
            "[Startup]\nphysics = Jolt\n[Jolt]\nPhysicsStepRate = 0\n",
        )
        .expect("config");
        let physics = crate::Physics::start_unbudgeted(&config, 1.0 / 11.0).expect("thread");
        physics
            .set_scene_terrain(&level_map(terrain))
            .expect("terrain");
        let (parts, rays) = hull_fallback_recording();
        let prims: Vec<ScenePrim> = parts.iter().map(|part| part.prim).collect();
        assert_eq!(
            physics.sync_scene_prims(Vec::new(), prims).expect("sync"),
            4
        );
        // The harness casts once the first step has run; buoyancy 1 leaves
        // every body where it was placed.
        physics.heartbeat(1.0 / 11.0).expect("heartbeat");
        for ray in &rays {
            let hits = physics
                .scene_rays(ray.origin, ray.direction, ray.length, filter, ray.limit)
                .expect("rays");
            assert_eq!(hits.len(), ray.want, "{}: span", ray.name);
            for (hit, want) in hits.iter().zip(&ray.hits) {
                assert_eq!(hit.body, want.body, "{}: body handle", ray.name);
                assert_eq!(hit.user_data, want.user_data, "{}: user data", ray.name);
                assert_eq!(
                    hit.child_user_data, want.child_user_data,
                    "{}: child user data",
                    ray.name
                );
                assert_eq!(
                    hit.distance.to_bits(),
                    want.distance_bits,
                    "{}: distance",
                    ray.name
                );
                assert_eq!(
                    hit.point.map(f32::to_bits),
                    want.point,
                    "{}: point",
                    ray.name
                );
                assert_eq!(
                    hit.normal.map(f32::to_bits),
                    want.normal,
                    "{}: normal",
                    ray.name
                );
            }
        }
    }

    /// Q136 (P3.40b): the toggle that re-cooks a cut prim, replayed against
    /// `fixtures/jolt-record/toggle-cells.txt`. Three one-metre hollow boxes
    /// (ProfileHollow 25000) placed non-physical at z=40 over flat 25 m
    /// terrain, tipped (0.5,0.5,0.5,0.5): each closes on a static triangle
    /// mesh, opens on its convex cells at beat 1 (`RecreateBody`,
    /// `JoltPrim.cs` 1196–1221), falls four beats, and closes back on a mesh
    /// at beat 5 at the drained mid-fall pose. The second and third prims
    /// carry Phantom, and Phantom plus volume detect, so the P3.40 layer
    /// precedence must survive each re-cook. The recording reads the actor
    /// cache, the backend body state and the cook facts twice; this replays
    /// the body side, which is what the scene owns.
    #[test]
    fn the_recorded_recook_toggle_matches() {
        use crate::live_flags::{POSITION_M, VELOCITY_MPS};

        let _hold = hold_jolt();
        let recording = include_str!("../../../fixtures/jolt-record/toggle-cells.txt");
        assert_eq!(fixture_word(recording, "scenario"), "toggle-cells");
        assert_eq!(fixture_word(recording, "channel"), "harness");
        assert_eq!(fixture_word(recording, "physics_rate_hz"), "0");
        assert_eq!(fixture_word(recording, "reads"), "2");
        let hex = |text: &str| u32::from_str_radix(text, 16).expect("bits");
        let terrain = hex_f32(fixture_word(recording, "terrain"));
        let gravity_z = hex_f32(fixture_word(recording, "gravity_z"));
        let damping = hex_f32(fixture_word(recording, "linear_damping"));
        let heartbeat = hex_f32(fixture_word(recording, "heartbeat"));
        let steps: u32 = fixture_word(recording, "collision_steps")
            .parse()
            .expect("steps");
        let beats: Vec<i32> = fixture_word(recording, "beats")
            .split_whitespace()
            .map(|beat| beat.parse().expect("beats"))
            .collect();
        assert_eq!(beats.len(), 2, "the toggle lands on and off one beat each");
        let (on_beat, off_beat) = (beats[0], beats[1]);
        assert!(on_beat > 0 && off_beat > on_beat, "beats {beats:?}");
        assert!(
            gravity_z.is_finite() && gravity_z < 0.0,
            "gravity {gravity_z}"
        );
        assert!(damping.is_finite() && damping >= 0.0, "damping {damping}");
        assert!(
            heartbeat.is_finite() && heartbeat > 0.0,
            "heartbeat {heartbeat}"
        );
        assert!(steps >= 1, "collision steps {steps}");

        struct Phase {
            step: i32,
            handle: u32,
            physical: bool,
            phantom: bool,
            volume: bool,
            layer: String,
            motion: String,
            active: bool,
            /// The actor cache the recreate reads: `_position` and
            /// `_velocity` as the drain left them (`JoltPrim.cs` 717–721).
            cache: [f32; 3],
            cache_velocity: [f32; 3],
        }
        struct Body {
            handle: u32,
            position: [f32; 3],
            velocity: [f32; 3],
            rotation: [f32; 4],
            angular: [f32; 3],
        }
        struct Mass {
            hulls: u32,
            volume_bits: u64,
            factor_bits: u32,
            kind: String,
        }
        let mut prims: Vec<ScenePrim> = Vec::new();
        let mut dynamics: Vec<PrimDynamics> = Vec::new();
        let mut phase_map: std::collections::BTreeMap<String, Phase> =
            std::collections::BTreeMap::new();
        let mut body_map: std::collections::BTreeMap<String, Body> =
            std::collections::BTreeMap::new();
        let mut mass_map: std::collections::BTreeMap<(u32, String), Mass> =
            std::collections::BTreeMap::new();
        for line in recording.lines() {
            if let Some(rest) = line.strip_prefix("shape ") {
                let tokens: Vec<&str> = rest.split_whitespace().collect();
                let at = |name: &str| tokens.iter().position(|w| *w == name).expect(name) + 1;
                let u8_at = |name: &str| tokens[at(name)].parse::<u8>().expect(name);
                let u16_at = |name: &str| tokens[at(name)].parse::<u16>().expect(name);
                let real = |name: &str| f32::from_bits(hex(tokens[at(name)]));
                let triple = |name: &str| {
                    [
                        f32::from_bits(hex(tokens[at(name)])),
                        f32::from_bits(hex(tokens[at(name) + 1])),
                        f32::from_bits(hex(tokens[at(name) + 2])),
                    ]
                };
                let local: u32 = tokens[0].parse().expect("local");
                assert_eq!(tokens[at("physical")], "0", "{local}: placed non-physical");
                assert_eq!(tokens[at("buoyancy")], "0", "{local}: no buoyancy");
                prims.push(ScenePrim {
                    local,
                    shape: ScenePrimShape::Profile(ProfilePrim {
                        profile_begin: u16_at("begin"),
                        profile_end: u16_at("end"),
                        path_begin: 0,
                        path_end: 0,
                        profile_curve: u8_at("profile"),
                        path_curve: u8_at("path"),
                        profile_hollow: u16_at("hollow"),
                        path_scale_x: u8_at("scale"),
                        path_scale_y: tokens[at("scale") + 1].parse().expect("scale y"),
                        path_shear_x: 0,
                        path_shear_y: 0,
                        path_twist: 0,
                        path_twist_begin: 0,
                        path_taper_x: 0,
                        path_taper_y: 0,
                        path_skew: 0,
                        path_radius_offset: 0,
                        path_revolutions: 0,
                        size: triple("size"),
                    }),
                    position: triple("pos"),
                    rotation: [
                        f32::from_bits(hex(tokens[at("rot")])),
                        f32::from_bits(hex(tokens[at("rot") + 1])),
                        f32::from_bits(hex(tokens[at("rot") + 2])),
                        f32::from_bits(hex(tokens[at("rot") + 3])),
                    ],
                    // The Phantom and volume-detect flags the harness set on
                    // the actor before the first read; the static phase line
                    // below carries them.
                    sensor: false,
                    phantom: false,
                    physical: false,
                    convex: tokens[at("convex")] == "1",
                    dynamics: None,
                    link_root: local,
                    friction: real("friction"),
                    restitution: real("restitution"),
                });
                // The material each part's dynamic body reads, as the
                // recording read it back from the actor (`JoltPrim.cs` 1292,
                // 1436; the buoyancy above is 0).
                dynamics.push(PrimDynamics {
                    density: real("density"),
                    gravity_modifier: real("gravity"),
                    buoyancy: 0.0,
                });
            } else if let Some(rest) = line.strip_prefix("phase ") {
                let tokens: Vec<&str> = rest.split_whitespace().collect();
                let at = |name: &str| tokens.iter().position(|w| *w == name).expect(name) + 1;
                let onoff = |name: &str| tokens[at(name)] == "1";
                let real = |name: &str| f32::from_bits(hex(tokens[at(name)]));
                phase_map.insert(
                    tokens[0].to_owned(),
                    Phase {
                        step: tokens[at("step")].parse().expect("step"),
                        handle: tokens[at("handle")].parse().expect("handle"),
                        physical: onoff("is_physical"),
                        phantom: onoff("is_phantom"),
                        volume: onoff("is_volume"),
                        layer: tokens[at("layer")].to_owned(),
                        motion: tokens[at("motion")].to_owned(),
                        active: onoff("active"),
                        cache: [real("px"), real("py"), real("pz")],
                        cache_velocity: [real("vx"), real("vy"), real("vz")],
                    },
                );
            } else if let Some(rest) = line.strip_prefix("body ") {
                let tokens: Vec<&str> = rest.split_whitespace().collect();
                let at = |name: &str| tokens.iter().position(|w| *w == name).expect(name) + 1;
                let real = |name: &str| f32::from_bits(hex(tokens[at(name)]));
                body_map.insert(
                    tokens[0].to_owned(),
                    Body {
                        handle: tokens[at("handle")].parse().expect("handle"),
                        position: [real("bx"), real("by"), real("bz")],
                        velocity: [real("bvx"), real("bvy"), real("bvz")],
                        rotation: [real("qx"), real("qy"), real("qz"), real("qw")],
                        angular: [real("ax"), real("ay"), real("az")],
                    },
                );
            } else if let Some(rest) = line.strip_prefix("mass ") {
                let tokens: Vec<&str> = rest.split_whitespace().collect();
                let at = |name: &str| tokens.iter().position(|w| *w == name).expect(name) + 1;
                let local: u32 = tokens[0].parse().expect("local");
                mass_map.insert(
                    (local, tokens[at("phase")].to_owned()),
                    Mass {
                        hulls: tokens[at("hulls")].parse().expect("hulls"),
                        volume_bits: u64::from_str_radix(tokens[at("volume")], 16).expect("volume"),
                        factor_bits: u32::from_str_radix(tokens[at("factor")], 16).expect("factor"),
                        // The kind is the last field, and the cells label
                        // carries a space ("hulls(prim x4)").
                        kind: tokens[at("kind")..].join(" "),
                    },
                );
            }
        }
        assert_eq!(prims.len(), 3, "the recording has three prims");
        assert_eq!(dynamics.len(), 3);
        assert_eq!(phase_map.len(), 9, "three prims, three phases each");
        assert_eq!(body_map.len(), 9);
        assert_eq!(mass_map.len(), 9);

        let config = ferroan_config::Config::parse(
            "[Startup]\nphysics = Jolt\n[Jolt]\nPhysicsStepRate = 0\n",
        )
        .expect("config");
        let physics = crate::Physics::start_unbudgeted(&config, 1.0 / 11.0).expect("thread");
        physics
            .set_scene_terrain(&level_map(terrain))
            .expect("terrain");

        // The Phantom and volume-detect flags come from the static phase
        // lines, and the placements and tips from the shape lines, before the
        // descriptors move into the scene.
        let mut locals: Vec<u32> = Vec::new();
        let mut placements: Vec<[f32; 3]> = Vec::new();
        let mut rotations: Vec<[f32; 4]> = Vec::new();
        for prim in &mut prims {
            let local = prim.local;
            let static_phase = phase_map
                .get(&format!("static-{local}"))
                .unwrap_or_else(|| panic!("static-{local}"));
            prim.phantom = static_phase.phantom;
            prim.sensor = static_phase.volume;
            locals.push(local);
            placements.push(prim.position);
            rotations.push(prim.rotation);
        }
        assert_eq!(
            physics.sync_scene_prims(Vec::new(), prims).expect("sync"),
            3
        );

        let layer_value = |name: &str| match name {
            "Static" => LAYER_STATIC,
            "Dynamic" => LAYER_DYNAMIC,
            "Phantom" => LAYER_PHANTOM,
            "Sensor" => LAYER_SENSOR,
            other => panic!("unknown layer {other}"),
        };
        let motion_value = |name: &str| match name {
            "Static" => 0,
            "Kinematic" => 1,
            "Dynamic" => 2,
            other => panic!("unknown motion {other}"),
        };
        let cook_kind = |kind: &str| {
            if kind.starts_with("hulls(prim x") {
                PrimCookKind::Cells
            } else if kind.starts_with("hull(mesher)") {
                PrimCookKind::Hull
            } else if kind.starts_with("mesh(mesher)") {
                PrimCookKind::Mesh
            } else if kind.starts_with("bbox(") {
                PrimCookKind::Analytic
            } else {
                panic!("unknown kind {kind}");
            }
        };
        let near = |label: &str, got: [f32; 3], want: [f32; 3], limit: f32| {
            for (index, (left, right)) in got.iter().zip(want).enumerate() {
                assert!(
                    left.is_finite() && right.is_finite() && (left - right).abs() <= limit,
                    "{label}[{index}] {:08X} vs {:08X}",
                    left.to_bits(),
                    right.to_bits()
                );
            }
        };
        // One phase of one prim: the handle, the layer and motion the
        // recreated body carries, the pose and spin the body state reads, and
        // the cook facts. A phase that fell compares its position inside the
        // free-fall envelope; every other value is bit-exact, as the
        // non-fall state is.
        let check = |state: &PrimBodyState, local: u32, phase: &str, fallen: bool| {
            let line = phase_map
                .get(&format!("{phase}-{local}"))
                .unwrap_or_else(|| panic!("{phase}-{local}"));
            let body = body_map
                .get(&format!("{phase}-{local}"))
                .unwrap_or_else(|| panic!("{phase}-{local} body"));
            let mass = mass_map
                .get(&(local, phase.to_owned()))
                .unwrap_or_else(|| panic!("{phase} mass {local}"));
            let want_step = match phase {
                "static" => 0,
                "dynamic" => on_beat,
                "static2" => off_beat,
                other => panic!("unknown phase {other}"),
            };
            assert_eq!(line.step, want_step, "{phase}-{local}: step");
            assert_eq!(
                line.physical,
                phase == "dynamic",
                "{phase}-{local}: physical"
            );
            // The P3.40 precedence the recording's own flags must win.
            assert_eq!(
                crate::live_flags::collision_layer(line.volume, line.phantom, line.physical),
                line.layer.as_str(),
                "{phase}-{local}: layer precedence"
            );
            assert_eq!(state.handle, line.handle, "{phase}-{local}: handle");
            assert_eq!(state.handle, body.handle, "{phase}-{local}: body handle");
            assert_eq!(
                state.layer,
                layer_value(&line.layer),
                "{phase}-{local}: layer"
            );
            assert_eq!(
                state.motion,
                motion_value(&line.motion),
                "{phase}-{local}: motion"
            );
            assert_eq!(state.sensor, line.volume, "{phase}-{local}: sensor");
            assert!(!line.active, "{phase}-{local}: recorded active");
            assert!(
                !state.active,
                "{phase}-{local}: the recreated body is asleep"
            );
            assert_eq!(
                state.rotation.map(f32::to_bits),
                body.rotation.map(f32::to_bits),
                "{phase}-{local}: orientation"
            );
            assert_eq!(
                state.angular.map(f32::to_bits),
                body.angular.map(f32::to_bits),
                "{phase}-{local}: spin"
            );
            // A static body holds no velocity (Jolt answers zero without
            // motion properties), and the dynamic one has not been stepped.
            assert_eq!(
                state.velocity.map(f32::to_bits),
                body.velocity.map(f32::to_bits),
                "{phase}-{local}: body velocity"
            );
            if fallen {
                near(
                    &format!("{phase}-{local} position"),
                    state.position,
                    body.position,
                    POSITION_M,
                );
            } else {
                assert_eq!(
                    state.position.map(f32::to_bits),
                    body.position.map(f32::to_bits),
                    "{phase}-{local}: position"
                );
            }
            assert_eq!(
                state.kind,
                cook_kind(&mass.kind),
                "{phase}-{local}: cook kind"
            );
            assert_eq!(state.hulls, mass.hulls, "{phase}-{local}: hull count");
            assert_eq!(
                state.mass_volume_bits, mass.volume_bits,
                "{phase}-{local}: mass volume"
            );
            assert_eq!(
                state.mass_factor_bits, mass.factor_bits,
                "{phase}-{local}: mass factor"
            );
        };

        // The static phase: the recording reads it right after the adds,
        // before any step. The mesh cook, asleep, at the placement.
        let mut static_handles: Vec<u32> = Vec::new();
        for local in &locals {
            let state = physics
                .scene_prim_body_state(*local)
                .expect("read")
                .expect("placed");
            static_handles.push(state.handle);
            check(&state, *local, "static", false);
        }
        // The not-applied paths: the same flag, and an id that is not placed.
        let again = physics
            .set_scene_prim_physical(locals[0], false, None)
            .expect("toggle");
        assert!(!again.applied, "the same physical flag does not recreate");
        let stranger = physics
            .set_scene_prim_physical(u32::MAX, true, None)
            .expect("toggle");
        assert!(
            !stranger.applied,
            "an id that is not placed does not recreate"
        );
        assert!(
            physics
                .scene_prim_body_state(u32::MAX)
                .expect("read")
                .is_none(),
            "an unplaced id reads nothing"
        );

        // Beat 0's step: the static bodies do not move.
        physics.heartbeat(1.0 / 11.0).expect("heartbeat");

        // Beat 1: the toggle to physical, before that beat's step, which is
        // where the recording snaps (`JoltPrim.cs` 1168–1221).
        for (index, local) in locals.iter().enumerate() {
            let toggle = physics
                .set_scene_prim_physical(*local, true, Some(dynamics[index]))
                .expect("toggle");
            assert!(toggle.applied, "{local}: the toggle recreates");
            let state = toggle.state.expect("the new body reports");
            let carried = toggle.carried.expect("the recreate carries a pose");
            check(&state, *local, "dynamic", false);
            // The preserved state at the first toggle: the static body never
            // moved, so the recreate carries the placement at rest, tipped as
            // it was placed.
            assert_eq!(
                carried.position.map(f32::to_bits),
                placements[index].map(f32::to_bits),
                "{local}: carried position"
            );
            assert_eq!(carried.velocity, [0.0; 3], "{local}: carried velocity");
            assert_eq!(carried.angular, [0.0; 3], "{local}: carried spin");
            assert_eq!(
                carried.rotation.map(f32::to_bits),
                rotations[index].map(f32::to_bits),
                "{local}: carried rotation"
            );
            // Each recreate takes the slot the removed body freed one
            // generation on: +0x0100_0000 per toggle.
            assert_eq!(
                state.handle,
                static_handles[index] + 0x0100_0000,
                "{local}: handle chain"
            );
        }

        // Beats 1 to 4: four steps of free fall.
        for _ in 0..4 {
            physics.heartbeat(1.0 / 11.0).expect("heartbeat");
        }

        // Beat 5: the toggle back, at the drained mid-fall pose.
        for (index, local) in locals.iter().enumerate() {
            let toggle = physics
                .set_scene_prim_physical(*local, false, None)
                .expect("toggle");
            assert!(toggle.applied, "{local}: the return toggle recreates");
            let state = toggle.state.expect("the new body reports");
            let carried = toggle.carried.expect("the recreate carries a pose");
            check(&state, *local, "static2", true);
            assert_eq!(
                state.handle,
                static_handles[index] + 0x0200_0000,
                "{local}: handle chain"
            );
            // The preserved state at the return toggle: the body fell four
            // beats, and the recreate carries where it is and how fast it is
            // going. The recording's static2 phase line is the actor cache
            // the recreate read (`JoltPrim.cs` 717–721).
            let recorded = phase_map
                .get(&format!("static2-{local}"))
                .unwrap_or_else(|| panic!("static2-{local}"));
            near(
                &format!("{local} carried position"),
                carried.position,
                recorded.cache,
                POSITION_M,
            );
            near(
                &format!("{local} carried velocity"),
                carried.velocity,
                recorded.cache_velocity,
                VELOCITY_MPS,
            );
            assert_eq!(
                carried.rotation.map(f32::to_bits),
                rotations[index].map(f32::to_bits),
                "{local}: the fall did not turn the prim"
            );
            // It fell: below where it was placed, and straight down.
            assert!(
                carried.position[2] < placements[index][2] - POSITION_M,
                "{local}: the prim fell"
            );
            assert!(
                (carried.position[0] - placements[index][0]).abs() <= POSITION_M
                    && (carried.position[1] - placements[index][1]).abs() <= POSITION_M,
                "{local}: the fall moved sideways"
            );
            // And the fall is the free flight the recording's own gravity,
            // damping and beat give.
            assert!(
                crate::live_flags::phantom_fall_matches(&crate::live_flags::PhantomFall {
                    heartbeats: (off_beat - on_beat) as u32,
                    start: placements[index],
                    start_velocity: [0.0; 3],
                    position: carried.position,
                    velocity: carried.velocity,
                    gravity_z,
                    damping,
                    heartbeat,
                    collision_steps: steps,
                }),
                "{local}: the fall is free flight"
            );
        }
    }

    /// The mass bits [`analytic-envelope.txt`] records for its one-metre dynamic
    /// box, read out of the recording rather than written as a literal here. The
    /// pin carries the same number: `JoltPrim.Mass` (1228–1236) reads a lone
    /// physical part's `_backend.GetBodyMass(_body)`, and that record is the mass
    /// the backend set at creation as volume × density
    /// (`JoltPhysicsBackend.cs` 2520–2523), which does not touch the simulation.
    fn recorded_dynamic_box_mass_bits() -> u32 {
        let text = std::fs::read_to_string(fixture("jolt-record/analytic-envelope.txt"))
            .expect("analytic envelope");
        for line in text.lines() {
            let words: Vec<&str> = line.split_whitespace().collect();
            if words.first() != Some(&"shape") || words.get(1) != Some(&"box-dynamic") {
                continue;
            }
            let bits = words
                .iter()
                .position(|word| *word == "mass")
                .and_then(|at| words.get(at + 1))
                .expect("the dynamic box line carries a mass")
                .to_string();
            return u32::from_str_radix(&bits, 16).expect("the recorded mass is hex");
        }
        panic!("analytic-envelope.txt carries no box-dynamic shape line");
    }

    /// The record mass [`materials.txt`]'s `init slab` leg records for a
    /// static part — the zero the backend's record holds for a body it was
    /// never given a mass to (`JoltPhysicsBackend.cs` `float mass = 0f`,
    /// 2113–2123, `rec.Mass` at 2150–2158) — read out of the recording rather
    /// than written as a literal here. The leg is `MaterialsOracle`'s
    /// `AppendDensityLine`/init writer over `MaterialsMass(state.Record)`,
    /// the pin's own record readout.
    fn recorded_static_record_mass_bits() -> u32 {
        let text =
            std::fs::read_to_string(fixture("jolt-record/materials.txt")).expect("materials");
        for line in text.lines() {
            let words: Vec<&str> = line.split_whitespace().collect();
            if words.first() != Some(&"init") || words.get(1) != Some(&"slab") {
                continue;
            }
            let bits = words
                .iter()
                .position(|word| *word == "recmass")
                .and_then(|at| words.get(at + 1))
                .expect("the init slab line carries a recmass")
                .to_string();
            return u32::from_str_radix(&bits, 16).expect("the recorded recmass is hex");
        }
        panic!("materials.txt carries no init slab line");
    }

    /// The density [`materials.txt`]'s `slab density` leg records as stored on
    /// a static part — 500, the pin's own setter call
    /// (`JoltPrim.cs` 1292–1309) — read out of the recording rather than
    /// written as a literal here. The writer is `AppendDensityLine`, whose
    /// columns are the requested value, `actor.Density` after the set and
    /// the record mass, so the stored density is the fourth word.
    fn recorded_slab_density_bits() -> u32 {
        let text =
            std::fs::read_to_string(fixture("jolt-record/materials.txt")).expect("materials");
        for line in text.lines() {
            let words: Vec<&str> = line.split_whitespace().collect();
            if words.first() != Some(&"slab") || words.get(1) != Some(&"density") {
                continue;
            }
            let bits = words
                .get(3)
                .expect("the slab density line carries the stored density")
                .to_string();
            return u32::from_str_radix(&bits, 16).expect("the recorded density is hex");
        }
        panic!("materials.txt carries no slab density line");
    }

    /// Q136 (P3.40b): the two branches [`toggle-cells.txt`] does not carry, so
    /// a wrong implementation there would still match the recording.
    ///
    /// A welded root is not toggled: its body is the compound, whose rebuild is
    /// P3.12b, and once the drain has welded it a child has left `prims` for
    /// its root's list (`RebuildCompoundNow`), so neither id recreates anything
    /// and neither body moves; a `delink` then gives the part back with the
    /// descriptor and the cook facts the weld kept, and it toggles from its own
    /// box. An analytic part re-cooks through the fast path, and a
    /// toggle that supplies no material reads the entry's stored one and then
    /// the actor defaults `AddToPhysics` starts from (`SceneObjectPart.cs`
    /// 5072–5076). The mass that default weighs is the one number here that
    /// tells it from an injected material, and both legs are measured off the
    /// body the recreate built — `scene_prim_mass` reads the backend's motion
    /// properties back — against the bits [`analytic-envelope.txt`]'s
    /// `box-dynamic` line recorded for the same box rather than a literal
    /// here: a one-metre box at the default density weighs what the pin
    /// recorded, and the stored material at 2000 sim units is twice that. A
    /// static body reads no mass: it has no motion properties.
    #[test]
    fn the_toggle_refuses_a_welded_root_and_recooks_an_analytic_part() {
        let _hold = hold_jolt();
        let dt = 1.0 / HEARTBEAT_HZ as f32;
        let config = ferroan_config::Config::parse(
            "[Startup]\nphysics = Jolt\n[Jolt]\nPhysicsStepRate = 0\n",
        )
        .expect("config");
        let physics = crate::Physics::start_unbudgeted(&config, dt).expect("thread");

        // A physical one-metre box root and its physical child 3 m east.
        let box_prim = |local: u32, root: u32, x: f32, physical: bool| crate::ScenePrim {
            local,
            shape: crate::ScenePrimShape::Analytic(crate::AnalyticShape::Box { half: [0.5; 3] }),
            position: [x, 128.0, 40.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            sensor: false,
            phantom: false,
            physical,
            convex: false,
            dynamics: physical.then_some(PrimDynamics {
                density: BODY_DEFAULT_DENSITY,
                gravity_modifier: 1.0,
                buoyancy: 0.0,
            }),
            link_root: root,
            friction: 0.6,
            restitution: 0.5,
        };
        assert_eq!(
            physics
                .sync_scene_prims(
                    Vec::new(),
                    vec![
                        box_prim(8101, 8101, 128.0, true),
                        box_prim(8102, 8101, 131.0, true)
                    ],
                )
                .expect("sync"),
            2
        );
        // The weld waits for the drain at the top of the next heartbeat, as
        // `link` waits for `DrainDirtyLinksets`: until then the child keeps the
        // body it was placed with and reads as a part of its own.
        assert!(
            physics
                .scene_prim_body_state(8102)
                .expect("state")
                .is_some()
        );
        // In that window neither end of the queued weld is toggled: the root's
        // body is about to become the compound and the child's is about to join
        // it, and a toggle here would write the `weld` the rebuild reads.
        let pending_root = physics
            .scene_prim_body_state(8101)
            .expect("state")
            .expect("the root is placed");
        for local in [8101, 8102] {
            let refused = physics
                .set_scene_prim_physical(local, false, None)
                .expect("toggle");
            assert!(
                !refused.applied,
                "{local}: a queued weld is not toggled before the drain"
            );
            assert!(refused.state.is_none(), "{local}: nothing reports");
            assert!(refused.carried.is_none(), "{local}: nothing carries");
        }
        assert_eq!(
            physics.scene_prim_body_state(8101).expect("state"),
            Some(pending_root),
            "the refusal leaves the root's body alone"
        );
        assert!(
            physics
                .scene_prim_body_state(8102)
                .expect("state")
                .is_some(),
            "the refusal leaves the child placed"
        );
        physics.heartbeat(f64::from(dt)).expect("heartbeat");
        // The drain has welded it: the child has left the table for the root's
        // compound, so its id places nothing and recreates nothing.
        assert!(
            physics
                .scene_prim_body_state(8102)
                .expect("state")
                .is_none()
        );
        let root = physics
            .scene_prim_body_state(8101)
            .expect("state")
            .expect("the root is placed");
        assert_eq!(root.motion, 2, "the welded root is a dynamic body");
        let refused = physics
            .set_scene_prim_physical(8101, false, None)
            .expect("toggle");
        assert!(!refused.applied, "a welded root is not toggled");
        assert!(refused.state.is_none(), "nothing reports");
        assert!(refused.carried.is_none(), "nothing carries");
        let kept = physics
            .scene_prim_body_state(8101)
            .expect("state")
            .expect("the root stays placed");
        assert_eq!(kept.handle, root.handle, "the compound body stays");
        assert_eq!(kept.motion, root.motion, "the motion stays");
        assert_eq!(kept.layer, root.layer, "the layer stays");
        assert_eq!(kept.position, root.position, "the pose stays");
        assert_eq!(kept.rotation, root.rotation, "the orientation stays");
        assert!(
            !physics
                .set_scene_prim_physical(8102, true, None)
                .expect("toggle")
                .applied
        );
        // A `delink` gives the part back as a placed part, with the descriptor
        // and the cook facts the weld kept: its own body at the pose the root
        // carried it to, weighing its own box and no cells, and a toggle that
        // re-cooks from the part rather than from the compound.
        assert!(physics.delink_scene_prim(8102).expect("delink"));
        let freed = physics
            .scene_prim_body_state(8102)
            .expect("state")
            .expect("the delinked part is placed");
        assert_eq!(freed.motion, 2, "the delinked part is dynamic");
        assert_eq!(freed.layer, LAYER_DYNAMIC, "on the dynamic layer");
        assert_ne!(
            freed.handle, kept.handle,
            "its own body, not the compound's"
        );
        assert_eq!(
            freed.kind,
            PrimCookKind::Analytic,
            "its own box, which the weld never recooked"
        );
        assert_eq!(freed.hulls, 1, "one shape, not the compound's cells");
        assert_eq!(
            freed.mass_volume_bits, 0,
            "an analytic part weighs no cells"
        );
        assert_eq!(
            freed.mass_factor_bits,
            1.0f32.to_bits(),
            "the factor of no cells"
        );
        let actor = physics
            .scene_prim_state(8102)
            .expect("read")
            .expect("the part is held");
        assert!(actor.body && !actor.welded, "the part is a part again");
        let off = physics
            .set_scene_prim_physical(8102, false, None)
            .expect("toggle");
        assert!(
            off.applied,
            "a delinked part toggles from its own descriptor"
        );
        let static_leg = off.state.expect("the new body reports");
        assert_eq!(static_leg.motion, 0, "static");
        assert_eq!(static_leg.layer, LAYER_STATIC, "on the static layer");
        assert!(
            physics.scene_prim_mass(8102).expect("mass").is_none(),
            "a static body reads no mass"
        );

        // An analytic part placed non-physical with no material: a static body
        // of one box shape.
        assert_eq!(
            physics
                .sync_scene_prims(
                    Vec::new(),
                    vec![crate::ScenePrim {
                        physical: false,
                        dynamics: None,
                        ..box_prim(8103, 8103, 136.0, false)
                    }],
                )
                .expect("sync"),
            1
        );
        let static_state = physics
            .scene_prim_body_state(8103)
            .expect("state")
            .expect("the analytic part is placed");
        assert_eq!(static_state.motion, 0, "static");
        assert_eq!(static_state.layer, LAYER_STATIC);
        assert_eq!(static_state.kind, PrimCookKind::Analytic);
        assert_eq!(static_state.hulls, 1);

        // The toggle supplies no material, so the entry's and then the defaults
        // choose: the fast path re-cooks, and the body weighs what the pin
        // recorded for a one-metre dynamic box.
        let toggle = physics
            .set_scene_prim_physical(8103, true, None)
            .expect("toggle");
        assert!(toggle.applied, "the analytic part recreates");
        let state = toggle.state.expect("the new body reports");
        let carried = toggle.carried.expect("the recreate carries a pose");
        assert_eq!(state.handle, static_state.handle + 0x0100_0000, "the chain");
        assert_eq!(state.motion, 2, "dynamic");
        assert_eq!(state.layer, LAYER_DYNAMIC);
        assert!(!state.sensor, "no volume detect");
        assert!(!state.active, "asleep until the next heartbeat");
        assert_eq!(state.position, [136.0, 128.0, 40.0], "where the object is");
        assert_eq!(state.rotation, [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(state.velocity, [0.0; 3]);
        assert_eq!(state.angular, [0.0; 3]);
        assert_eq!(state.kind, PrimCookKind::Analytic, "the fast path");
        assert_eq!(state.hulls, 1, "one shape");
        assert_eq!(
            state.mass_volume_bits, 0,
            "an analytic shape weighs nothing extra"
        );
        assert_eq!(
            state.mass_factor_bits,
            1.0f32.to_bits(),
            "no cells to divide by"
        );
        assert_eq!(carried.position, [136.0, 128.0, 40.0]);
        assert_eq!(carried.rotation, [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(carried.velocity, [0.0; 3]);
        assert_eq!(carried.angular, [0.0; 3]);
        let mass = physics
            .scene_prim_mass(8103)
            .expect("mass")
            .expect("the dynamic body reads a mass");
        let recorded = recorded_dynamic_box_mass_bits();
        assert_eq!(
            mass.to_bits(),
            recorded,
            "the built body weighs what the pin recorded for a one-metre box at the default density"
        );

        // And back: an analytic part is analytic in both states, as the pin's
        // constructor records it (P3.4), and a static body reads no mass.
        let back = physics
            .set_scene_prim_physical(8103, false, None)
            .expect("toggle");
        assert!(back.applied, "the toggle back recreates");
        let static_again = back.state.expect("the new body reports");
        assert_eq!(
            static_again.handle,
            state.handle + 0x0100_0000,
            "the chain steps again"
        );
        assert_eq!(static_again.motion, 0, "static");
        assert_eq!(static_again.layer, LAYER_STATIC);
        assert_eq!(static_again.kind, PrimCookKind::Analytic);
        assert_eq!(static_again.hulls, 1);
        assert_eq!(static_again.position, state.position, "it never moved");
        assert_eq!(
            physics.scene_prim_mass(8103).expect("mass"),
            None,
            "a static body has no motion properties to read a mass from"
        );

        // The middle leg of the fallback: a part synced with a material and no
        // physical flag keeps that material in its entry, and a toggle that
        // supplies none reads it back rather than the default. `place_prim`
        // makes such a part a dynamic body already (`ScenePrim.dynamics` is
        // what it matches on), so this is the state the scene's own producer
        // never makes and a caller that supplies a material for a non-physical
        // part does.
        assert_eq!(
            physics
                .sync_scene_prims(
                    Vec::new(),
                    vec![crate::ScenePrim {
                        physical: false,
                        dynamics: Some(PrimDynamics {
                            density: 2000.0,
                            gravity_modifier: 1.0,
                            buoyancy: 0.0,
                        }),
                        ..box_prim(8104, 8104, 140.0, false)
                    }],
                )
                .expect("sync"),
            1
        );
        let stored = physics
            .set_scene_prim_physical(8104, true, None)
            .expect("toggle");
        assert!(stored.applied, "the part with a stored material recreates");
        assert_eq!(
            physics
                .scene_prim_mass(8104)
                .expect("mass")
                .expect("the dynamic body reads a mass")
                .to_bits(),
            (f32::from_bits(recorded) * 2.0).to_bits(),
            "the entry's stored density, not the default: 2000 sim units are twice the default, and the pin weighs volume x density (`JoltPrim.cs` 1322)"
        );

        // The material survives the toggle in both directions, as the pin's
        // actor keeps it: `IsPhysical` touches no material field, so an off
        // toggle leaves the entry's material and an on toggle that supplies
        // none rebuilds at the part's own density and not at the default.
        let off = physics
            .set_scene_prim_physical(8104, false, None)
            .expect("toggle");
        assert!(off.applied, "the part with a stored material toggles back");
        assert_eq!(off.state.expect("the new body reports").motion, 0, "static");
        assert!(
            physics.scene_prim_mass(8104).expect("mass").is_none(),
            "a static body reads no mass"
        );
        let again = physics
            .set_scene_prim_physical(8104, true, None)
            .expect("toggle");
        assert!(again.applied, "and back on");
        assert_eq!(
            again.state.expect("the new body reports").motion,
            2,
            "dynamic"
        );
        assert_eq!(
            physics
                .scene_prim_mass(8104)
                .expect("mass")
                .expect("the dynamic body reads a mass")
                .to_bits(),
            (f32::from_bits(recorded) * 2.0).to_bits(),
            "the part's own density after an off toggle, which an entry that dropped it would answer at the default"
        );
    }

    /// A cells cook that won one cell answers the hull it fell back to, and
    /// the entry says hull. `CookPrimCells` (`JoltScene.cs` 1907–1908) rejects
    /// a one-cell set, `CookMeshShapeCore` (1691–1712) then falls through to
    /// `hull(mesher)` at 1712 and leaves `massVolume` at the 0.0 it was given
    /// at 1285, so the kind the part stores is what the cook made and not what
    /// it asked for. `hull-cells.txt`'s `box` case is that part at the pin: an uncut
    /// square-profile box, 2×3×4 m, whose build won one cell of eight points
    /// (`build winner … pieces 1 spans 1 cells 1`, `hull 0 points 8`,
    /// `failed 0`). The toggle runs it both ways round — a physical box is
    /// asked for its cells and answers the hull, a non-physical one is its
    /// triangle mesh, and the second on-toggle is the hull again.
    #[test]
    fn the_toggle_reports_the_hull_a_one_cell_cook_falls_back_to() {
        let _hold = hold_jolt();
        let recording = include_str!("../../../fixtures/jolt-record/hull-cells.txt");
        let mut rows: Vec<Vec<String>> = Vec::new();
        let mut inside = false;
        for line in recording.lines() {
            if let Some(rest) = line.strip_prefix("case ") {
                inside = rest == "box";
                continue;
            }
            if inside {
                rows.push(line.split_whitespace().map(str::to_string).collect());
            }
        }
        assert!(!rows.is_empty(), "the recording has no box case");
        let row_of = |key: &str| -> Vec<String> {
            rows.iter()
                .find(|row| row.first().is_some_and(|word| word == key))
                .cloned()
                .unwrap_or_else(|| panic!("{key} is missing from the box case"))
        };
        let value = |key: &str| -> String {
            row_of(key)
                .get(1)
                .cloned()
                .unwrap_or_else(|| panic!("{key} has no value"))
        };
        // The facts this test rests on, read off the recording rather than
        // assumed: the build succeeded and its winner is one cell, so the cells
        // cook is refused and the hull is what the part becomes.
        assert_eq!(value("failed"), "0", "the build succeeded");
        assert_eq!(value("cells"), "1", "the box case won one cell");
        let winner = rows
            .iter()
            .find(|row| {
                row.first().is_some_and(|word| *word == "build")
                    && row.get(1).is_some_and(|word| *word == "winner")
            })
            .unwrap_or_else(|| panic!("the box case records no winner"));
        assert_eq!(
            winner.last().map(String::as_str),
            Some("1"),
            "the winner's cell count is its last word: {winner:?}"
        );
        let words = row_of("size");
        assert_eq!(words.len(), 4, "the recorded size is three words");
        let size: [f32; 3] = words[1..]
            .iter()
            .map(|word| f32::from_bits(u32::from_str_radix(word, 16).expect("size bits")))
            .collect::<Vec<f32>>()
            .try_into()
            .expect("three size words");
        assert!(
            size.iter().all(|side| *side > 0.0) && size.iter().all(|side| side.is_finite()),
            "the recorded size {size:?} is a part the mesher can cook"
        );
        let number = |key: &str| -> u8 { value(key).parse().expect(key) };
        let profile = ProfilePrim {
            profile_begin: value("profile_begin").parse().expect("profile_begin"),
            profile_end: value("profile_end").parse().expect("profile_end"),
            path_begin: value("path_begin").parse().expect("path_begin"),
            path_end: value("path_end").parse().expect("path_end"),
            profile_curve: number("profile_curve"),
            path_curve: number("path_curve"),
            profile_hollow: value("hollow").parse().expect("hollow"),
            path_scale_x: number("path_scale_x"),
            path_scale_y: number("path_scale_y"),
            path_shear_x: 0,
            path_shear_y: 0,
            path_twist: 0,
            path_twist_begin: 0,
            path_taper_x: 0,
            path_taper_y: 0,
            path_skew: 0,
            path_radius_offset: 0,
            path_revolutions: 0,
            size,
        };
        let config = ferroan_config::Config::parse(
            "[Startup]\nphysics = Jolt\n[Jolt]\nPhysicsStepRate = 0\n",
        )
        .expect("config");
        let physics =
            crate::Physics::start_unbudgeted(&config, 1.0 / HEARTBEAT_HZ as f32).expect("thread");
        let part = |physical: bool| crate::ScenePrim {
            local: 8201,
            shape: crate::ScenePrimShape::Profile(profile),
            position: [128.0, 128.0, 40.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            sensor: false,
            phantom: false,
            physical,
            convex: false,
            dynamics: physical.then_some(PrimDynamics {
                density: BODY_DEFAULT_DENSITY,
                gravity_modifier: 1.0,
                buoyancy: 0.0,
            }),
            link_root: 8201,
            friction: 0.6,
            restitution: 0.5,
        };
        assert_eq!(
            physics
                .sync_scene_prims(Vec::new(), vec![part(true)])
                .expect("sync"),
            1
        );
        let placed = physics
            .scene_prim_body_state(8201)
            .expect("state")
            .expect("the box is placed");
        assert_eq!(
            placed.kind,
            PrimCookKind::Hull,
            "one cell is refused, so the part is the hull the cells cook fell back to"
        );
        assert_eq!(placed.hulls, 1, "the hull is one shape");
        assert_eq!(
            placed.mass_volume_bits, 0,
            "a fallback weighs no mass volume, which `JoltScene.cs` 1707–1712 never sets"
        );
        assert_eq!(placed.motion, 2, "a physical part is dynamic");
        assert_eq!(placed.layer, LAYER_DYNAMIC, "on the dynamic layer");
        let off = physics
            .set_scene_prim_physical(8201, false, None)
            .expect("toggle");
        assert!(off.applied, "the toggle is applied");
        let off = off.state.expect("the new body reports");
        assert_eq!(
            off.kind,
            PrimCookKind::Mesh,
            "a non-physical part is its mesh"
        );
        assert_eq!(off.motion, 0, "static");
        assert_eq!(off.layer, LAYER_STATIC, "on the static layer");
        assert_eq!(
            off.mass_volume_bits, 0,
            "a mesh cook weighs no mass volume either"
        );
        let on = physics
            .set_scene_prim_physical(8201, true, None)
            .expect("toggle");
        assert!(on.applied, "and back on");
        let on = on.state.expect("the new body reports");
        assert_eq!(
            on.kind,
            PrimCookKind::Hull,
            "the second on-toggle re-cooks the same one-cell part to the same hull"
        );
        assert_eq!(on.hulls, 1, "still one shape");
        assert_eq!(on.mass_volume_bits, 0, "still no mass volume");
        assert_eq!(on.motion, 2, "dynamic");
    }

    /// A material edit reaches the descriptor the toggle re-cooks from. The
    /// entry holds a part's material three times — the descriptor `place_prim`
    /// stored, the actor fields a rebuild reads (`JoltPrim.cs` 2122–2124) and
    /// the body itself — while the pin holds it once: its setters write
    /// `_friction` and `_restitution` on the actor (1382–1432) and
    /// `CreateBodyInternal` reads them off the part (579–580). The setter
    /// wrote the actor fields and the body but not the descriptor, so a part
    /// the frame edited between placements toggled at the material it was
    /// placed with. The reading is the entry's own, white-box: the descriptor
    /// after the edit, and the actor fields the two toggles rebuild at it. A
    /// welded child's descriptor travels with its `delink`, so the same edit
    /// reaches the part it gives back.
    #[test]
    fn a_material_edit_reaches_the_descriptor_a_toggle_recooks_from() {
        let _hold = hold_jolt();
        run_scene(|scene| {
            let part = |local: u32, root: u32| crate::ScenePrim {
                local,
                shape: crate::ScenePrimShape::Analytic(crate::AnalyticShape::Box {
                    half: [0.5; 3],
                }),
                position: [128.0 + (local % 8) as f32, 128.0, 40.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
                sensor: false,
                phantom: false,
                physical: true,
                convex: false,
                dynamics: Some(PrimDynamics {
                    density: BODY_DEFAULT_DENSITY,
                    gravity_modifier: 1.0,
                    buoyancy: 0.0,
                }),
                link_root: root,
                friction: BOX_FRICTION,
                restitution: BOX_RESTITUTION,
            };
            assert_eq!(scene.sync_prims(&[], &[part(7511, 7511)]), 1);
            assert_eq!(
                scene.prims[&7511].prim.friction, BOX_FRICTION,
                "the part is placed at the default material"
            );
            // The frame's material-only edit, which is what
            // `Physics::set_scene_prim_materials` forwards.
            assert!(scene.set_prim_material(7511, 0.9, 0.25));
            assert_eq!(scene.prims[&7511].prim.friction, 0.9, "the descriptor");
            assert_eq!(scene.prims[&7511].prim.restitution, 0.25, "the descriptor");
            assert_eq!(
                scene.prims[&7511]
                    .weld
                    .expect("the part's actor fields")
                    .friction,
                0.9,
                "the actor fields"
            );
            // An off toggle then an on toggle rebuilds the actor fields from
            // the descriptor, so the recreate lands on the edited pair and
            // not on the placement's.
            assert!(
                scene
                    .set_prim_physical(7511, false, None)
                    .expect("toggle")
                    .applied
            );
            assert!(
                scene
                    .set_prim_physical(7511, true, None)
                    .expect("toggle")
                    .applied
            );
            let rebuilt = scene.prims[&7511].weld.expect("the part's actor fields");
            assert_eq!(
                rebuilt.friction, 0.9,
                "the recreate reads the edit, not the placement"
            );
            assert_eq!(rebuilt.restitution, 0.25);
            // The welded child, whose entry leaves `prims` for the root's list
            // at the drain and whose descriptor the `delink` gives back.
            assert_eq!(
                scene.sync_prims(&[], &[part(7521, 7521), part(7522, 7521)]),
                2
            );
            scene.drain_dirty_links();
            assert!(
                !scene.prims.contains_key(&7522),
                "the child welded into its root"
            );
            assert!(scene.set_prim_material(7522, 0.75, 0.35));
            let child = scene.prims[&7521]
                .children
                .iter()
                .find(|child| child.local == 7522)
                .expect("the welded child");
            assert_eq!(child.prim.friction, 0.75, "the child's descriptor");
            assert_eq!(child.prim.restitution, 0.35, "the child's descriptor");
            assert_eq!(child.part.friction, 0.75, "the child's actor fields");
            assert_eq!(child.part.restitution, 0.35, "the child's actor fields");
            Ok(())
        });
    }

    /// The review's test for the toggle's actor read: a static part whose
    /// density and gravity modifier a live set moved, toggled on with no
    /// descriptor, builds at what the actor holds and not at the placement
    /// (`JoltPrim.cs` 585, 592, 1292–1311, 1436–1447, 1813–1819). The
    /// expectations are read out of the recordings rather than written from
    /// the build's own formula: the density is what the `slab density` leg
    /// records stored on a static part, the mass is what
    /// [`analytic-envelope.txt`] records for a one-metre dynamic box at the
    /// default density scaled by that density over 1000 — exact in f32, as
    /// the recorded ratio and the recorded 10.0 are — and the static zero is
    /// what the `init slab` leg records for the record a static body holds.
    /// The materials recording's own `init load` (1.25 at density 1000)
    /// against `weight density` (1.875 at 1500) legs carry the same
    /// volume-times-density rule the pin's `ComputeMass` applies
    /// (`JoltPrim.cs` 64 and 1311, `JoltPhysicsBackend.cs` 2192–2199).
    #[test]
    fn a_density_and_gravity_edit_reaches_the_body_a_toggle_builds() {
        let _hold = hold_jolt();
        run_scene(|scene| {
            // The recordings' anchors for this scenario, read rather than
            // written: the density the pin stored on a static part, the mass
            // the pin recorded for a one-metre dynamic box at the default
            // density, and the zero a static body's record holds. The ratio
            // 500 over 1000 and the product with the recorded 10.0 are both
            // exact in f32.
            let density = f32::from_bits(recorded_slab_density_bits());
            let toggled_mass =
                f32::from_bits(recorded_dynamic_box_mass_bits()) * (density / BODY_DEFAULT_DENSITY);
            let static_zero = f32::from_bits(recorded_static_record_mass_bits());
            // A static one-metre box placed without a descriptor: the actor
            // starts at the SOP defaults and the static body's record holds
            // the zero a static body records (`JoltPhysicsBackend.cs`
            // `float mass = 0f`, which the `init slab` leg's `recmass`
            // records).
            let part = crate::ScenePrim {
                local: 7601,
                shape: crate::ScenePrimShape::Analytic(crate::AnalyticShape::Box {
                    half: [0.5; 3],
                }),
                position: [128.0, 128.0, 40.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
                sensor: false,
                phantom: false,
                physical: false,
                convex: false,
                dynamics: None,
                link_root: 7601,
                friction: BOX_FRICTION,
                restitution: BOX_RESTITUTION,
            };
            assert_eq!(scene.sync_prims(&[], &[part]), 1);
            let before = scene.prim_read(7601).expect("the part reads");
            assert_eq!(
                before.mass,
                Some(static_zero),
                "a static body records no mass"
            );
            // The frame's material edits, which the live setters store on the
            // actor only: the density the `slab density` leg records and
            // gravity modifier 0.
            assert_eq!(
                scene.set_prim_density(7601, density),
                PrimSet::Applied,
                "a static part stores the density and takes no mass"
            );
            assert_eq!(
                scene.set_prim_gravity_modifier(7601, 0.0),
                PrimSet::Applied,
                "a static part stores the modifier and writes nothing"
            );
            // The toggle with no descriptor rebuilds at the actor.
            assert!(
                scene
                    .set_prim_physical(7601, true, None)
                    .expect("toggle")
                    .applied
            );
            let after = scene.prim_read(7601).expect("the part reads");
            assert_eq!(
                after.mass,
                Some(toggled_mass),
                "the body was built at density 500, not the placement's 1000"
            );
            // The mass is the one the body was created with, read back from
            // the backend's motion properties as the sibling test measures.
            assert_eq!(
                scene.prim_mass(7601),
                Some(toggled_mass),
                "the built body holds the recorded mass"
            );
            assert_eq!(
                after.gravity_factor.to_bits(),
                0.0f32.to_bits(),
                "the body was built at gravity factor 0, not the placement's 1"
            );
            assert_eq!(after.sim_density.to_bits(), recorded_slab_density_bits());
            assert_eq!(after.gravity_modifier.to_bits(), 0.0f32.to_bits());
            // The descriptor mirrors the actor the body was built from.
            assert_eq!(
                scene.prims[&7601].prim.dynamics,
                Some(PrimDynamics {
                    density,
                    gravity_modifier: 0.0,
                    buoyancy: 0.0,
                }),
                "the descriptor mirrors the actor"
            );
            let weld = scene.prims[&7601].weld.expect("the part's actor fields");
            assert_eq!(weld.density.to_bits(), 5.0f32.to_bits(), "the weld");
            assert_eq!(weld.gravity_factor.to_bits(), 0.0f32.to_bits(), "the weld");
            // The factor the body was built with is the factor it feels: two
            // beats of gravity move a floating box nowhere, where the stale
            // modifier 1 would have dropped it about 0.16 m.
            step_more(scene, 2);
            let state = scene.prim_body_state(7601).expect("body");
            let placed = [128.0, 128.0, 40.0];
            for axis in 0..3 {
                assert!(
                    (state.position[axis] - placed[axis]).abs() < 1e-3,
                    "the floating box moved: {state:?}"
                );
                assert!(state.velocity[axis].abs() < 1e-3, "it fell: {state:?}");
            }
            Ok(())
        });
    }

    /// The review's second half: a toggle the frame supplies material to
    /// stores it on the actor under the setters' own rules, so a later
    /// setter's equality guard compares against the value the body holds and
    /// not against a placement a live set has moved on from. Before the fix
    /// the guard's "unchanged" early return in `set_prim_density`
    /// (`JoltPrim.cs` 1300) skipped a real change: the body held 500's mass
    /// while the actor still read the placement's 1000. The refusal leg at
    /// the end carries the same rule through the build: a non-finite supply
    /// is refused onto the actor and leaves it, and the body is still built
    /// at what the actor holds — the recorded one-metre box mass and factor
    /// 0 — where a build that read the supplied fields raw would answer the
    /// unscaled default density's mass and the fallback modifier's factor.
    #[test]
    fn a_supplied_toggle_stores_its_material_on_the_actor() {
        let _hold = hold_jolt();
        run_scene(|scene| {
            // The recordings' anchors, read rather than written: the mass
            // the pin recorded for a one-metre dynamic box at the default
            // density, the density the `slab density` leg stored on a static
            // part, and the zero a static body's record holds. The ratio 500
            // over 1000 and the product with the recorded 10.0 are exact in
            // f32.
            let density = f32::from_bits(recorded_slab_density_bits());
            let box_mass = f32::from_bits(recorded_dynamic_box_mass_bits());
            let static_zero = f32::from_bits(recorded_static_record_mass_bits());
            let stored_mass = box_mass * (density / BODY_DEFAULT_DENSITY);
            // A physical one-metre box placed at the SOP defaults: the body
            // is dynamic at `PhysicalDensity` 10.0, and its record holds the
            // mass the envelope recording measured for that same box.
            let part = crate::ScenePrim {
                local: 7602,
                shape: crate::ScenePrimShape::Analytic(crate::AnalyticShape::Box {
                    half: [0.5; 3],
                }),
                position: [128.0, 128.0, 40.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
                sensor: false,
                phantom: false,
                physical: true,
                convex: false,
                dynamics: Some(PrimDynamics {
                    density: BODY_DEFAULT_DENSITY,
                    gravity_modifier: 1.0,
                    buoyancy: 0.0,
                }),
                link_root: 7602,
                friction: BOX_FRICTION,
                restitution: BOX_RESTITUTION,
            };
            assert_eq!(scene.sync_prims(&[], &[part]), 1);
            assert_eq!(
                scene.prim_read(7602).expect("the part reads").mass,
                Some(box_mass),
                "the placed body's record"
            );
            assert_eq!(
                scene.prim_mass(7602),
                Some(box_mass),
                "and the body the placement built holds it"
            );
            // An off toggle leaves the static body's zero in the cache, not
            // the removed dynamic body's mass.
            assert!(
                scene
                    .set_prim_physical(7602, false, None)
                    .expect("toggle")
                    .applied
            );
            assert_eq!(
                scene.prim_read(7602).expect("the part reads").mass,
                Some(static_zero),
                "a static body's record holds the zero"
            );
            assert_eq!(
                scene.prim_mass(7602),
                None,
                "a static body reads no mass: it has no motion properties"
            );
            // An on toggle the frame supplies: the density the `slab density`
            // leg records and modifier 0.
            assert!(
                scene
                    .set_prim_physical(
                        7602,
                        true,
                        Some(PrimDynamics {
                            density,
                            gravity_modifier: 0.0,
                            buoyancy: 0.0,
                        })
                    )
                    .expect("toggle")
                    .applied
            );
            let after = scene.prim_read(7602).expect("the part reads");
            assert_eq!(after.mass, Some(stored_mass), "the body was built at 500");
            assert_eq!(
                scene.prim_mass(7602),
                Some(stored_mass),
                "and the body the toggle built holds it"
            );
            assert_eq!(
                after.sim_density.to_bits(),
                recorded_slab_density_bits(),
                "the actor"
            );
            assert_eq!(
                after.gravity_modifier.to_bits(),
                0.0f32.to_bits(),
                "the actor"
            );
            assert_eq!(
                scene.prims[&7602].prim.dynamics,
                Some(PrimDynamics {
                    density,
                    gravity_modifier: 0.0,
                    buoyancy: 0.0,
                }),
                "the descriptor mirrors the actor"
            );
            // The setters' guards now compare against what the body holds:
            // an equal set is the pin's early return, and the placement's
            // old value is a real change again.
            assert_eq!(
                scene.set_prim_density(7602, density),
                PrimSet::Unchanged,
                "the body already holds 500"
            );
            assert_eq!(
                scene.set_prim_gravity_modifier(7602, 0.0),
                PrimSet::Unchanged,
                "the body already holds modifier 0"
            );
            assert_eq!(
                scene.set_prim_density(7602, 1000.0),
                PrimSet::Applied,
                "the placement's value is a real change the guard must not skip"
            );
            assert_eq!(
                scene.prim_read(7602).expect("the part reads").mass,
                Some(box_mass),
                "the applied mass followed the set"
            );
            assert_eq!(
                scene.prim_mass(7602),
                Some(box_mass),
                "and the body the set re-weighed holds it"
            );
            // The refusal leg: a non-finite supply is refused onto the actor
            // and leaves it (`JoltPrim.cs` 1297, 1441), and the body is built
            // at what the actor holds — density 1000 and modifier 0 from the
            // legs above — so the one-metre box weighs the recorded 10.0 at
            // factor 0. A build that read the supplied fields raw would build
            // at `PrimDynamics`' fallbacks instead: the unscaled default
            // density 1000.0, which weighs 1000.0 through the same one-metre
            // box, and the fallback modifier 1, which gives factor 1.
            let refused = PrimDynamics {
                density: f32::NAN,
                gravity_modifier: f32::NAN,
                buoyancy: f32::NAN,
            };
            assert!(
                scene
                    .set_prim_physical(7602, false, None)
                    .expect("toggle")
                    .applied
            );
            assert!(
                scene
                    .set_prim_physical(7602, true, Some(refused))
                    .expect("toggle")
                    .applied
            );
            let after_refusal = scene.prim_read(7602).expect("the part reads");
            assert_eq!(
                after_refusal.mass,
                Some(box_mass),
                "the refused supply built the body at the actor's density, not the fallback's"
            );
            assert_eq!(
                scene.prim_mass(7602),
                Some(box_mass),
                "and the body the refusal rebuilt holds the recorded mass"
            );
            assert_eq!(
                after_refusal.gravity_factor.to_bits(),
                0.0f32.to_bits(),
                "and at the actor's modifier 0, not the fallback modifier 1"
            );
            assert_eq!(
                after_refusal.sim_density.to_bits(),
                BODY_DEFAULT_DENSITY.to_bits(),
                "the refusal left the actor's stored density"
            );
            assert_eq!(
                after_refusal.gravity_modifier.to_bits(),
                0.0f32.to_bits(),
                "the refusal left the actor's stored modifier"
            );
            assert_eq!(
                scene.prims[&7602].prim.dynamics,
                Some(PrimDynamics {
                    density: BODY_DEFAULT_DENSITY,
                    gravity_modifier: 0.0,
                    buoyancy: 0.0,
                }),
                "the mirror follows the actor the refusal left"
            );
            Ok(())
        });
    }

    /// The wake box follows the part through the toggle: a physical-to-static
    /// recreate leaves the part where the carried pose put it, and a material
    /// set on the now-static part wakes around there and not around the
    /// placement (`JoltPrim.cs` 1129–1137, 1429). The shape is the materials
    /// recording's wake leg — a load asleep on a static surface wakes when the
    /// surface's friction changes — with the surface toggled and moved first.
    #[test]
    fn a_toggle_moves_the_part_and_the_wake_box_follows_it() {
        let _hold = hold_jolt();
        run_scene(|scene| {
            scene.set_height_map(&level_map(25.0)).expect("terrain");
            scene.update((1.0 / HEARTBEAT_HZ) as f32, 6).expect("step");
            // The part: a static one-metre box high over the terrain. No
            // bounce on the way down, so it lands flat and sleeps.
            let box_part =
                |local: u32, half: [f32; 3], position: [f32; 3], physical: bool| crate::ScenePrim {
                    local,
                    shape: crate::ScenePrimShape::Analytic(crate::AnalyticShape::Box { half }),
                    position,
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    sensor: false,
                    phantom: false,
                    physical,
                    convex: false,
                    dynamics: physical.then_some(PrimDynamics {
                        density: BODY_DEFAULT_DENSITY,
                        gravity_modifier: 1.0,
                        buoyancy: 0.0,
                    }),
                    link_root: local,
                    friction: BOX_FRICTION,
                    restitution: 0.0,
                };
            assert_eq!(
                scene.sync_prims(
                    &[],
                    &[box_part(7603, [0.5; 3], [128.0, 128.0, 40.0], false)]
                ),
                1
            );
            // The toggle to physical, then the fall to the terrain and the
            // sleep on it.
            assert!(
                scene
                    .set_prim_physical(7603, true, None)
                    .expect("toggle")
                    .applied
            );
            let mut rested = false;
            for _ in 0..200 {
                step_more(scene, 1);
                let state = scene.prim_body_state(7603).expect("body");
                if !scene.prims[&7603].pending && !state.active {
                    rested = true;
                    break;
                }
            }
            assert!(rested, "the box did not come to rest on the terrain");
            let pose = scene.prim_body_state(7603).expect("body").position;
            assert!(
                (25.0..26.0).contains(&pose[2]),
                "the box did not land on the terrain: {pose:?}"
            );
            // The toggle back to static, at the pose the fall left.
            assert!(
                scene
                    .set_prim_physical(7603, false, None)
                    .expect("toggle")
                    .applied
            );
            // The load: a 0.2 m box resting on the part's new top, which the
            // first beats put to sleep as it is.
            assert_eq!(
                scene.sync_prims(
                    &[],
                    &[box_part(
                        7604,
                        [0.1; 3],
                        [pose[0], pose[1], pose[2] + 0.6],
                        true
                    )]
                ),
                1
            );
            let mut slept = false;
            for _ in 0..100 {
                step_more(scene, 1);
                let state = scene.prim_body_state(7604).expect("body");
                if !scene.prims[&7604].pending && !state.active {
                    slept = true;
                    break;
                }
            }
            assert!(slept, "the load did not sleep on the part");
            assert!(
                !scene.prim_read(7604).expect("the load reads").active,
                "the load sleeps before the set"
            );
            // A material set on the now-static part wakes what rests on it —
            // around where the toggle left the part, 14 m below its
            // placement, and not around the placement.
            assert!(scene.set_prim_material(7603, 0.9, 0.25), "the set ran");
            assert!(
                scene.prim_read(7604).expect("the load reads").active,
                "the load woke around the toggle's pose, not the placement's"
            );
            Ok(())
        });
    }

    /// Q136: the toggle's rotation round trip on the one placed shape whose
    /// axis correction is not the identity. Every other shape `cook_inputs`
    /// answers cooks with `IDENTITY_ROTATION`, where the conjugate and the
    /// re-multiply are unobservable and dropping either half keeps the suite
    /// green; a cylinder answers the quarter turn about X that Pin9's
    /// `CookPrimShape` stores for one (`CreateFromAxisAngle(UnitX, PI/2)`,
    /// because Jolt's cylinder axis is Y and an SL cylinder's is Z), so both
    /// halves move numbers. The placement is read out of `linkset-cyl.txt` —
    /// the recording's tipped child, the one `shape` line whose rotation is
    /// not the identity — and the expected body frame is stated as recorded
    /// bits rather than recomputed with the helper under test: the child is
    /// tipped by exactly the correction, so the body sits at the correction
    /// composed with itself, and two quarter turns about one axis make a half
    /// turn about it. Placed non-physical at that rotation and toggled
    /// physical and back: the recreate carries the body's rotation, takes the
    /// correction off it and puts it back, so the new body answers what the
    /// old one held while the entry's wake box holds the prim-frame rotation —
    /// the two a quarter turn apart, orders of magnitude past the round trip's
    /// float dust.
    #[test]
    fn a_cylinder_toggle_round_trips_the_rotation_past_the_axis_correction() {
        let _hold = hold_jolt();
        // `linkset-cyl.txt`'s own tipped child: the one `shape` line whose
        // rotation is not the identity — the recording's root stands upright.
        // Read here so the placement below and the classifier's correction
        // beside it are both the recording's bits, and neither is derived
        // from the code under test.
        let hex = |word: &str| u32::from_str_radix(word, 16).expect("hex bits");
        let tipped: Vec<[f32; 4]> = include_str!("../../../fixtures/jolt-record/linkset-cyl.txt")
            .lines()
            .filter(|line| line.starts_with("shape "))
            .map(|line| {
                let words: Vec<&str> = line.split(' ').collect();
                let start = words.iter().position(|word| *word == "rot").expect("rot") + 1;
                std::array::from_fn(|index| f32::from_bits(hex(words[start + index])))
            })
            .filter(|rot| *rot != [0.0, 0.0, 0.0, 1.0])
            .collect();
        assert_eq!(tipped.len(), 1, "the recording tips exactly one child");
        let prim_rotation = tipped[0];
        run_scene(move |scene| {
            let no_cuts = crate::PrimCuts {
                profile_begin: 0,
                profile_end: 0,
                profile_hollow: 0,
                path_twist: 0,
                path_twist_begin: 0,
                path_begin: 0,
                path_end: 0,
                path_taper_x: 0,
                path_taper_y: 0,
                path_scale_x: 100,
                path_scale_y: 100,
                path_shear_x: 0,
                path_shear_y: 0,
            };
            let shape = crate::analytic_shape(0, 16, no_cuts, [1.0, 1.0, 2.0])
                .expect("the production classifier answers the cylinder");
            let axis = match shape {
                crate::AnalyticShape::Cylinder { axis, .. } => axis,
                other => panic!("the classifier answered a {other:?}"),
            };
            // The production classifier's correction is the quarter turn the
            // recording tips the child with: the same bits, one read out of
            // `analytic.rs`'s constant and one out of the fixture.
            assert_eq!(
                axis, prim_rotation,
                "the classifier's correction is the recording's own tipped rotation"
            );
            let part = crate::ScenePrim {
                local: 8201,
                shape: crate::ScenePrimShape::Analytic(shape),
                position: [136.0, 128.0, 40.0],
                rotation: prim_rotation,
                sensor: false,
                phantom: false,
                physical: false,
                convex: false,
                dynamics: None,
                link_root: 8201,
                friction: 0.6,
                restitution: 0.5,
            };
            assert_eq!(scene.sync_prims(&[], &[part]), 1, "the cylinder places");
            let close = |a: [f32; 4], b: [f32; 4], what: &str| {
                for i in 0..4 {
                    assert!(
                        (a[i] - b[i]).abs() < 1e-5,
                        "{what}: {a:?} against {b:?} at component {i}"
                    );
                }
            };
            let apart = |a: [f32; 4], b: [f32; 4], what: &str| {
                assert!(
                    (0..4).any(|i| (a[i] - b[i]).abs() > 0.5),
                    "{what}: {a:?} and {b:?} are less than a quarter turn apart"
                );
            };
            // The body the placement made sits at the correction composed with
            // the prim rotation — and the child is tipped by exactly the
            // correction, so that composition is a half turn about X, whose
            // exact values are [1, 0, 0, 0] and whose float answer is a dust
            // off them (0.70710677² × 2 = 0.99999994). Stated here as
            // recorded bits: an expectation recomputed with
            // `numerics_multiply`, the helper under test, cannot fail when
            // that helper is wrong. The wake box holds the prim rotation.
            let body_rotation = [1.0_f32, 0.0, 0.0, 0.0];
            let placed = scene.prim_body_state(8201).expect("the placed body");
            close(
                placed.rotation,
                body_rotation,
                "the placement's body rotation",
            );
            close(
                scene.prims[&8201].place.rotation,
                prim_rotation,
                "the placement's wake box",
            );

            // On: the carried rotation is the old body's, the recreated body
            // answers it, and the wake box comes back to the prim frame.
            let on = scene.set_prim_physical(8201, true, None)?;
            assert!(on.applied, "a placed non-physical part toggles");
            let carried = on.carried.expect("the recreate carried a pose");
            close(carried.rotation, body_rotation, "the carried rotation");
            let recreated = on.state.expect("the recreated body's state");
            close(
                recreated.rotation,
                carried.rotation,
                "the recreated body keeps the rotation it carried",
            );
            close(
                scene.prims[&8201].place.rotation,
                prim_rotation,
                "the wake box follows the recreate back to the prim frame",
            );
            apart(
                scene.prims[&8201].place.rotation,
                recreated.rotation,
                "the correction is observable",
            );

            // Off again: the same round trip, landing where it started.
            let off = scene.set_prim_physical(8201, false, None)?;
            assert!(off.applied, "the part toggles back");
            let static_again = off.state.expect("the static body's state");
            close(
                static_again.rotation,
                recreated.rotation,
                "the round trip runs again without drifting",
            );
            close(
                scene.prims[&8201].place.rotation,
                prim_rotation,
                "the wake box holds the prim frame",
            );
            Ok(())
        })
    }

    /// Q136: the motion the toggle carries across the static phase. The pin's
    /// `CreateBodyInternal` hands the actor's `_velocity`/`_rotationalVelocity`
    /// cache to the next body it makes (`JoltPrim.cs` 573–574), and the cache
    /// outlives the body: a drain never writes a static one, so the toggle to
    /// non-physical leaves the removed body's motion in it — `toggle-cells`'s
    /// static2 phase lines record exactly that, the drained velocity
    /// `C0635D6E` while the new static body's own velocity reads zero. Every
    /// part the recording toggles is placed at rest, so a suite of rest-placed
    /// toggles cannot tell the retained motion from none; this one spins and
    /// falls a dynamic body first, then runs it off and on again and holds the
    /// recreated body to exactly what the removed one held, bit for bit — and
    /// the actor readout to the same values while the part is static. A second
    /// part covers the setter's own write: a spin set while the part is static
    /// is not pushed (the `_isPhysical` gate), is retained, and reaches the
    /// body the toggle to physical makes, because the pin's field is the
    /// actor's alone (`JoltPrim.cs` 1594–1605).
    #[test]
    fn a_toggle_carries_the_motion_the_static_phase_retained() {
        let _hold = hold_jolt();
        run_scene(|scene| {
            let part = crate::ScenePrim {
                local: 8202,
                shape: crate::ScenePrimShape::Analytic(crate::AnalyticShape::Box {
                    half: [0.5; 3],
                }),
                position: [136.0, 128.0, 40.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
                sensor: false,
                phantom: false,
                physical: true,
                convex: false,
                dynamics: Some(PrimDynamics {
                    density: BODY_DEFAULT_DENSITY,
                    gravity_modifier: 1.0,
                    buoyancy: 0.0,
                }),
                link_root: 8202,
                friction: BOX_FRICTION,
                restitution: BOX_RESTITUTION,
            };
            assert_eq!(scene.sync_prims(&[], &[part]), 1, "the box places dynamic");
            // A script's spin on the dynamic body: pushed through, as the
            // setter's `_isPhysical` gate allows.
            assert!(
                scene.set_prim_angular(8202, [0.0, 0.0, 2.0]),
                "the spin lands"
            );
            let spun = scene.prim_body_state(8202).expect("the placed body");
            assert_eq!(spun.angular, [0.0, 0.0, 2.0], "the spin reaches the body");
            // Four beats of free flight, so the body also carries a linear
            // velocity when the toggle to non-physical removes it.
            step_more(scene, 4);
            let fell = scene.prim_body_state(8202).expect("the falling body");
            assert!(
                fell.velocity[2] < -1.0,
                "four beats of fall give the body speed: {:?}",
                fell.velocity
            );
            assert_ne!(fell.angular, [0.0; 3], "the spin survives the fall");
            // Off: the static body holds none of the motion, and the actor's
            // readout answers the retained values while it does.
            let off = scene
                .set_prim_physical(8202, false, None)
                .expect("the toggle");
            assert!(off.applied, "the falling part toggles");
            let off_carried = off.carried.expect("the off toggle carried a pose");
            assert_eq!(
                off_carried.velocity, fell.velocity,
                "the off toggle carries the body's velocity"
            );
            assert_eq!(
                off_carried.angular, fell.angular,
                "the off toggle carries the body's spin"
            );
            let static_body = scene.prim_body_state(8202).expect("the static body");
            assert_eq!(
                static_body.velocity, [0.0; 3],
                "a static body holds no velocity"
            );
            assert_eq!(static_body.angular, [0.0; 3], "a static body holds no spin");
            let actor = scene.prim_state(8202).expect("the placed part");
            assert_eq!(
                actor.velocity, fell.velocity,
                "the readout answers the retained velocity"
            );
            assert_eq!(
                actor.angular, fell.angular,
                "the readout answers the retained spin"
            );
            // On: the retained motion goes onto the new dynamic body, exactly.
            let on = scene
                .set_prim_physical(8202, true, None)
                .expect("the toggle");
            assert!(on.applied, "the static part toggles back");
            let on_carried = on.carried.expect("the recreate carried a pose");
            assert_eq!(
                on_carried.velocity, fell.velocity,
                "the recreate carries the retained velocity"
            );
            assert_eq!(
                on_carried.angular, fell.angular,
                "the recreate carries the retained spin"
            );
            let recreated = on.state.expect("the recreated body's state");
            assert_eq!(
                recreated.velocity, fell.velocity,
                "the new dynamic body answers the retained velocity"
            );
            assert_eq!(
                recreated.angular, fell.angular,
                "the new dynamic body answers the retained spin"
            );
            // The setter's own cache: a spin set while the part is static is
            // not pushed, is retained, and reaches the body the toggle makes.
            let still = crate::ScenePrim {
                local: 8203,
                shape: crate::ScenePrimShape::Analytic(crate::AnalyticShape::Box {
                    half: [0.5; 3],
                }),
                position: [140.0, 128.0, 40.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
                sensor: false,
                phantom: false,
                physical: false,
                convex: false,
                dynamics: None,
                link_root: 8203,
                friction: BOX_FRICTION,
                restitution: BOX_RESTITUTION,
            };
            assert_eq!(scene.sync_prims(&[], &[still]), 1, "the static box places");
            assert!(
                scene.set_prim_angular(8203, [0.0, 0.0, 1.5]),
                "the spin lands"
            );
            let static_spun = scene.prim_body_state(8203).expect("the static body");
            assert_eq!(
                static_spun.angular, [0.0; 3],
                "the static body is not pushed"
            );
            let actor_spun = scene.prim_state(8203).expect("the placed part");
            assert_eq!(
                actor_spun.angular,
                [0.0, 0.0, 1.5],
                "the readout answers the spin the setter retained"
            );
            let on_still = scene
                .set_prim_physical(8203, true, None)
                .expect("the toggle");
            assert!(on_still.applied, "the static part toggles");
            let recreated_still = on_still.state.expect("the recreated body's state");
            assert_eq!(
                recreated_still.angular,
                [0.0, 0.0, 1.5],
                "the new dynamic body answers the setter's retained spin"
            );
            Ok(())
        })
    }

    /// Q136: the readouts of a part the scene's producer never makes. Synced
    /// with `physical: false` and a material, the part is a dynamic body
    /// already — `place_prim` matches on the descriptor's `dynamics` — and it
    /// steps and falls behind the flag. Both readouts answer the body, not
    /// the retained motion: the actor readout's dynamic answer is the body's
    /// own reads, which the pin's drain leaves in the actor's cache
    /// (`JoltPrim.cs` 678–727), and the toggle to physical carries them onto
    /// the new body, which is what `CreateBodyInternal` hands it (573–574).
    /// Keying either on the flag answered the retained rest the body had left
    /// behind, and disagreed with `prim_body_state`, which reads the body
    /// whatever the flag says.
    #[test]
    fn a_non_physical_part_synced_with_dynamics_answers_its_own_body() {
        let _hold = hold_jolt();
        run_scene(|scene| {
            let part = crate::ScenePrim {
                local: 8204,
                shape: crate::ScenePrimShape::Analytic(crate::AnalyticShape::Box {
                    half: [0.5; 3],
                }),
                position: [144.0, 128.0, 40.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
                sensor: false,
                phantom: false,
                physical: false,
                convex: false,
                dynamics: Some(PrimDynamics {
                    density: BODY_DEFAULT_DENSITY,
                    gravity_modifier: 1.0,
                    buoyancy: 0.0,
                }),
                link_root: 8204,
                friction: BOX_FRICTION,
                restitution: BOX_RESTITUTION,
            };
            assert_eq!(scene.sync_prims(&[], &[part]), 1, "the box places dynamic");
            // The flag is not the body: the placed body is dynamic and steps.
            let placed = scene.prim_body_state(8204).expect("the placed body");
            assert_eq!(placed.motion, 2, "a part with dynamics is a dynamic body");
            step_more(scene, 4);
            let fell = scene.prim_body_state(8204).expect("the falling body");
            assert!(
                fell.velocity[2] < -1.0,
                "four beats of fall give the body speed: {:?}",
                fell.velocity
            );
            // The actor readout answers the body for a dynamic part whatever
            // the flag says: the drain leaves the body's state in the cache.
            let actor = scene.prim_state(8204).expect("the placed part");
            assert_eq!(
                actor.velocity, fell.velocity,
                "the readout answers the falling body, not the retained rest"
            );
            // The toggle to physical carries the body's own reads onto the new
            // body, exactly — the pin's cache is the drain-written body state.
            let on = scene
                .set_prim_physical(8204, true, None)
                .expect("the toggle");
            assert!(on.applied, "the falling part toggles");
            let on_carried = on.carried.expect("the toggle carried a pose");
            assert_eq!(
                on_carried.velocity, fell.velocity,
                "the toggle carries the falling body's velocity"
            );
            let recreated = on.state.expect("the recreated body's state");
            assert_eq!(
                recreated.velocity, fell.velocity,
                "the new dynamic body answers the carried velocity"
            );
            Ok(())
        })
    }
}
