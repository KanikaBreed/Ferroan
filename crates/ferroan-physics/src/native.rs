// Copyright (c) 2026 Legion Builds
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.PhysicsModules.Jolt.Backend/JoltPhysicsBackend.cs
//   Source/OpenSim.Region.PhysicsModules.Jolt/JoltScene.cs
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4.
// This port remains available under MPL-2.0 and forms part of Ferroan's
// GPL-3.0-or-later work.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors.
// SPDX-License-Identifier: MPL-2.0

//! The Jolt bind: one physics system, and the region scene the drop steps.
//!
//! Pin9's backend calls `Foundation.Init(false)` and then builds a
//! `PhysicsSystem` from three layer tables (`JoltPhysicsBackend.cs`). Precision
//! here is the same single-precision native: the `double-precision` feature is
//! not enabled. [`PhysicsSystem`] is the smallest system joltc can create.
//! [`RegionScene`] is the harness drop: the region layer matrix, one padded
//! heightfield, one dynamic box, and `Update2` in the `Simulate` /
//! `SimulateSubsteps` order.

// The region helpers are `unsafe fn` because every statement in them is a
// native call. Each call site that enters them is one `unsafe` block whose
// `SAFETY` comment covers that whole call.
#![allow(unsafe_op_in_unsafe_fn)]
// The frame does not step the region scene on this row. The tests in this
// file are the caller, so a library build has no use of that scene yet.
#![cfg_attr(not(test), allow(dead_code))]

use std::error::Error;
use std::fmt;
use std::os::raw::c_void;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, Once, OnceLock, PoisonError};

use oxijolt_sys::{
    JPH_Activation_DontActivate, JPH_Body, JPH_Body_GetFriction, JPH_Body_GetMotionProperties,
    JPH_Body_GetPointVelocity, JPH_Body_GetRestitution, JPH_Body_IsDynamic,
    JPH_BodyCreationSettings_Create3, JPH_BodyCreationSettings_Destroy,
    JPH_BodyCreationSettings_SetAllowDynamicOrKinematic,
    JPH_BodyCreationSettings_SetAngularDamping, JPH_BodyCreationSettings_SetFriction,
    JPH_BodyCreationSettings_SetGravityFactor, JPH_BodyCreationSettings_SetLinearDamping,
    JPH_BodyCreationSettings_SetMassPropertiesOverride,
    JPH_BodyCreationSettings_SetMaxAngularVelocity, JPH_BodyCreationSettings_SetMaxLinearVelocity,
    JPH_BodyCreationSettings_SetOverrideMassProperties, JPH_BodyCreationSettings_SetRestitution,
    JPH_BodyID, JPH_BodyInterface, JPH_BodyInterface_ActivateBody,
    JPH_BodyInterface_CreateAndAddBody, JPH_BodyInterface_GetAngularVelocity,
    JPH_BodyInterface_GetLinearVelocity, JPH_BodyInterface_GetPosition,
    JPH_BodyInterface_GetRotation, JPH_BodyInterface_IsActive,
    JPH_BodyInterface_RemoveAndDestroyBody, JPH_BodyInterface_SetMotionQuality,
    JPH_BoxShape_Create, JPH_BroadPhaseLayer, JPH_BroadPhaseLayerInterface_Destroy,
    JPH_BroadPhaseLayerInterfaceTable_Create,
    JPH_BroadPhaseLayerInterfaceTable_MapObjectToBroadPhaseLayer, JPH_ContactListener,
    JPH_ContactListener_Create, JPH_ContactListener_Destroy, JPH_ContactListener_Procs,
    JPH_ContactListener_SetProcs, JPH_ContactManifold, JPH_ContactManifold_GetPenetrationDepth,
    JPH_ContactManifold_GetPointCount, JPH_ContactManifold_GetWorldSpaceContactPointOn1,
    JPH_ContactManifold_GetWorldSpaceContactPointOn2, JPH_ContactManifold_GetWorldSpaceNormal,
    JPH_ContactSettings, JPH_HeightFieldShapeSettings_Create,
    JPH_HeightFieldShapeSettings_CreateShape, JPH_Init, JPH_JobSystem, JPH_JobSystem_Destroy,
    JPH_JobSystemThreadPool_Create, JPH_MassProperties, JPH_Mat4,
    JPH_MotionProperties_GetLinearDamping, JPH_MotionQuality_Discrete, JPH_MotionType_Dynamic,
    JPH_MotionType_Static, JPH_ObjectLayer, JPH_ObjectLayerPairFilter_Destroy,
    JPH_ObjectLayerPairFilterTable_Create, JPH_ObjectLayerPairFilterTable_EnableCollision,
    JPH_ObjectVsBroadPhaseLayerFilter_Destroy, JPH_ObjectVsBroadPhaseLayerFilterTable_Create,
    JPH_OverrideMassProperties_CalculateInertia, JPH_PhysicsSettings, JPH_PhysicsSystem,
    JPH_PhysicsSystem_Create, JPH_PhysicsSystem_Destroy, JPH_PhysicsSystem_GetBodyInterface,
    JPH_PhysicsSystem_GetPhysicsSettings, JPH_PhysicsSystem_SetContactListener,
    JPH_PhysicsSystem_SetGravity, JPH_PhysicsSystem_SetPhysicsSettings, JPH_PhysicsSystem_Update2,
    JPH_PhysicsSystemSettings, JPH_Quat, JPH_RotatedTranslatedShapeSettings_Create2,
    JPH_RotatedTranslatedShapeSettings_CreateShape, JPH_Shape, JPH_Shape_Destroy,
    JPH_Shape_GetVolume, JPH_ShapeSettings_Destroy, JPH_TempAllocator, JPH_TempAllocator_Create,
    JPH_TempAllocator_Destroy, JPH_Vec3, JPH_Vec4, JobSystemThreadPoolConfig,
};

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
    /// `CreateAndAddBody` returned the invalid body id.
    Body,
    /// The heightfield or the box was refused before a native call.
    Bounds,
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
            Self::Body => f.write_str("Jolt returned no body"),
            Self::Bounds => f.write_str("heightfield or box was outside the region bounds"),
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

/// Object layers in `PhysicsLayer` order. Ten members at Pin9.
const REGION_OBJECT_LAYERS: u32 = 10;
const REGION_BROAD_PHASE_LAYERS: u32 = 3;
const LAYER_TERRAIN: u32 = 0;
const LAYER_STATIC: u32 = 1;
const LAYER_DYNAMIC: u32 = 2;
const LAYER_AVATAR: u32 = 3;
const LAYER_SENSOR: u32 = 4;
const LAYER_DEBRIS: u32 = 5;
const LAYER_AVATAR_QUERY: u32 = 6;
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
const BODY_ID_INVALID: u32 = 0xFFFF_FFFF;

/// Shipped `[Jolt]` values the drop's config records.
const GRAVITY_Z: f32 = -9.80665;
const VELOCITY_STEPS: u32 = 20;
const POSITION_STEPS: u32 = 2;
const SPECULATIVE_CONTACT_M: f32 = 0.02;
const SLEEP_VELOCITY: f32 = 0.03;
const TERRAIN_FRICTION: f32 = 0.4;
const TERRAIN_RESTITUTION: f32 = 0.05;
const BOX_FRICTION: f32 = 0.6;
const BOX_RESTITUTION: f32 = 0.5;
const LINEAR_DAMPING: f32 = 0.02;
const ANGULAR_DAMPING: f32 = 0.05;
const MAX_LINEAR_SPEED: f32 = 500.0;
const DENSITY_SCALE: f32 = 0.01;
const SIM_DENSITY: f32 = 1000.0;
const MIN_DYNAMIC_MASS: f32 = 1.0e-3;
const DEFAULT_CONVEX_RADIUS: f32 = 0.05;
const MIN_VELOCITY_FOR_RESTITUTION: f32 = 1.0;
const HEARTBEAT_HZ: f64 = 11.0;
const LEVEL_GROUND_M: f32 = 25.0;
const REGION_METRES: i32 = 256;
const DROP_HALF_M: f32 = 0.5;
/// `Course.Ground + 5 + 0.5`.
const DROP_Z: f32 = 30.5;
/// The harness stops the drop well inside this. A longer request is refused.
const MAX_DROP_HEARTBEATS: usize = 64;
/// Rest's sleep sample and the slope box's last sample sit under this.
const MAX_SCENE_HEARTBEATS: usize = 128;

/// A box kept beside the drop's single body.
struct HeldBody {
    id: JPH_BodyID,
    dynamic: bool,
    activated: bool,
}

/// One pose the body interface returns after a heartbeat.
#[derive(Clone, Copy, Debug)]
pub(crate) struct DropSample {
    pub steps: i32,
    pub position: [f32; 3],
    pub velocity: [f32; 3],
    pub angular: [f32; 3],
    pub rotation: [f32; 4],
}

/// Frozen contact-law numbers the step listener reads.
///
/// Each field is stored before the listener is published, except the step
/// length, which the physics thread stores before `Update2` and the job
/// threads load during that update.
struct ContactLaw {
    gravity_z: AtomicU32,
    penetration_slop: AtomicU32,
    position_share: AtomicU32,
    step_seconds: AtomicU32,
}

impl ContactLaw {
    fn new(gravity_z: f32, slop: f32, share: f32) -> Self {
        Self {
            gravity_z: AtomicU32::new(gravity_z.to_bits()),
            penetration_slop: AtomicU32::new(slop.to_bits()),
            position_share: AtomicU32::new(share.to_bits()),
            step_seconds: AtomicU32::new(0),
        }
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
    law: Box<ContactLaw>,
    terrain_shape: *mut JPH_Shape,
    terrain_inner: *mut JPH_Shape,
    box_shape: *mut JPH_Shape,
    terrain_body: JPH_BodyID,
    box_body: JPH_BodyID,
    activated: bool,
    /// Boxes added beside the drop's single box. The drop leaves this empty.
    more_shapes: Vec<*mut JPH_Shape>,
    more_bodies: Vec<HeldBody>,
    deterministic: bool,
    calls: Vec<String>,
    /// `Update2` calls on this scene. Past [`MAX_SCENE_HEARTBEATS`] is refused.
    updates: usize,
}

impl RegionScene {
    /// `Initialize` for the shipped drop: layers, broad phase, solver, damping
    /// inputs, gravity, the scratch allocator and one job pool.
    pub(crate) fn new() -> Result<Self, NativeError> {
        if !crate::thread::on_physics_thread() {
            return Err(NativeError::OffThread);
        }
        ensure_foundation()?;
        let _guard = system_lock();
        let threads = job_threads();
        // SAFETY: see `create_region`. The lock is held and Jolt is initialised.
        // The returned pointers are the ones this value owns.
        let created = unsafe { create_region(threads)? };
        let mut scene = Self {
            system: created.system,
            bodies: created.bodies,
            temp: created.temp,
            jobs: created.jobs,
            listener: created.listener,
            law: created.law,
            terrain_shape: std::ptr::null_mut(),
            terrain_inner: std::ptr::null_mut(),
            box_shape: std::ptr::null_mut(),
            terrain_body: BODY_ID_INVALID,
            box_body: BODY_ID_INVALID,
            activated: false,
            more_shapes: Vec::new(),
            more_bodies: Vec::new(),
            deterministic: created.deterministic,
            calls: Vec::new(),
            updates: 0,
        };
        let deterministic = scene.deterministic;
        scene.note(format!(
            "Initialize layers={REGION_OBJECT_LAYERS} broad={REGION_BROAD_PHASE_LAYERS} \
             bodies={REGION_MAX_BODIES} pairs={REGION_MAX_BODY_PAIRS} \
             contacts={REGION_MAX_CONTACT_CONSTRAINTS} gravity={:08X} \
             velocity_steps={VELOCITY_STEPS} position_steps={POSITION_STEPS} \
             speculative={:08X} sleep={:08X} job_threads={threads} \
             deterministic={deterministic}",
            GRAVITY_Z.to_bits(),
            SPECULATIVE_CONTACT_M.to_bits(),
            SLEEP_VELOCITY.to_bits()
        ));
        Ok(scene)
    }

    /// Level 256 m ground at 25 m, then the 1 m box at (128, 128, 30.5), stepped
    /// the way the harness steps `drop`. `physics_rate_hz` 0 is one step per
    /// heartbeat. A positive rate is `SimulateSubsteps`.
    pub(crate) fn stepped_drop(
        physics_rate_hz: f32,
        heartbeats: usize,
    ) -> Result<(Vec<DropSample>, Vec<String>), NativeError> {
        if heartbeats > MAX_DROP_HEARTBEATS {
            return Err(NativeError::Bounds);
        }
        let mut scene = Self::new()?;
        scene.set_level_terrain()?;
        let heartbeat = (1.0 / HEARTBEAT_HZ) as f32;
        let mut samples = Vec::with_capacity(heartbeats);
        // Warm-up is the heartbeat before Setup. The box does not exist yet.
        if physics_rate_hz > 0.0 {
            let mut accumulator = crate::substep::SubstepAccumulator::new(physics_rate_hz)
                .map_err(|_| NativeError::Bounds)?;
            let collision = collision_steps_at(physics_rate_hz);
            let warmup = accumulator.advance(f64::from(heartbeat));
            scene.note(format!("warmup substeps={warmup} collision={collision}"));
            for _ in 0..warmup {
                scene.update(accumulator.step_seconds(), collision)?;
            }
            scene.add_drop_box()?;
            for _ in 0..heartbeats {
                scene.activate_box();
                let n = accumulator.advance(f64::from(heartbeat));
                for _ in 0..n {
                    scene.update(accumulator.step_seconds(), collision)?;
                }
                let mut sample = scene.sample()?;
                sample.steps = n;
                samples.push(sample);
            }
        } else {
            scene.note("warmup one_step collision=6");
            scene.update(heartbeat, 6)?;
            scene.add_drop_box()?;
            for _ in 0..heartbeats {
                scene.activate_box();
                scene.update(heartbeat, 6)?;
                let mut sample = scene.sample()?;
                sample.steps = 1;
                samples.push(sample);
            }
        }
        let calls = scene.calls.clone();
        Ok((samples, calls))
    }

    fn note(&mut self, line: impl Into<String>) {
        if self.calls.len() < 256 {
            self.calls.push(line.into());
        }
    }

    fn set_level_terrain(&mut self) -> Result<(), NativeError> {
        let cell_count = REGION_METRES as usize;
        let samples = vec![LEVEL_GROUND_M; cell_count * cell_count];
        self.set_height_map(&samples)
    }

    /// `SetTerrain` for a 256 m map. The pad is the one `pad_heightfield` stores.
    fn set_height_map(&mut self, samples: &[f32]) -> Result<(), NativeError> {
        if self.terrain_body != BODY_ID_INVALID {
            return Err(NativeError::Bounds);
        }
        let field = crate::pad_heightfield(REGION_METRES, REGION_METRES, samples)
            .ok_or(NativeError::Bounds)?;
        let n = REGION_METRES as usize + 1;
        if field.len() != n * n {
            return Err(NativeError::Bounds);
        }
        let _guard = system_lock();
        // SAFETY: `field` is the padded square `SetTerrain` cooks. `n` is 257,
        // which is >= 3 and matches the buffer length. The copies below stay
        // inside that buffer. The physics thread holds `system_lock`. The
        // cooked pointers are stored on this scene and destroyed in `Drop`.
        unsafe {
            let (wrapper, inner) = cook_heightfield(&field, n)?;
            self.terrain_shape = wrapper;
            self.terrain_inner = inner;
            self.terrain_body = add_static_body(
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
            )?;
        }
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

    fn add_drop_box(&mut self) -> Result<(), NativeError> {
        let half = JPH_Vec3 {
            x: DROP_HALF_M,
            y: DROP_HALF_M,
            z: DROP_HALF_M,
        };
        let convex = convex_radius(half);
        let _guard = system_lock();
        // SAFETY: half extents are 0.5 and the convex radius is the clamped
        // `CreateBoxShape` value. The body is created inactive. Pointers are
        // stored here and destroyed in `Drop`. The physics thread holds the lock.
        unsafe {
            let shape = JPH_BoxShape_Create(&half, convex);
            if shape.is_null() {
                return Err(NativeError::Cook);
            }
            self.box_shape = shape.cast();
            let volume = JPH_Shape_GetVolume(self.box_shape);
            let mass = (volume * SIM_DENSITY * DENSITY_SCALE).max(MIN_DYNAMIC_MASS);
            self.box_body = add_dynamic_box(
                self.bodies,
                self.box_shape,
                JPH_Vec3 {
                    x: 128.0,
                    y: 128.0,
                    z: DROP_Z,
                },
                mass,
                1.0,
            )?;
            self.note(format!(
                "CreateBoxShape half={:08X} convex={:08X} volume={:08X} mass={:08X} body={:08X}",
                DROP_HALF_M.to_bits(),
                convex.to_bits(),
                volume.to_bits(),
                mass.to_bits(),
                self.box_body
            ));
        }
        Ok(())
    }

    fn activate_box(&mut self) {
        if self.activated || self.box_body == BODY_ID_INVALID {
            return;
        }
        let _guard = system_lock();
        // SAFETY: `box_body` is the id `CreateAndAddBody` returned for this
        // scene's box. `bodies` is the interface of `system`. The physics
        // thread holds the lock. The call wakes that one body.
        unsafe {
            JPH_BodyInterface_ActivateBody(self.bodies, self.box_body);
        }
        self.activated = true;
        self.note(format!("ActivateBody {:08X}", self.box_body));
    }

    fn update(&mut self, delta_time: f32, collision_steps: i32) -> Result<(), NativeError> {
        if self.updates >= MAX_SCENE_HEARTBEATS {
            return Err(NativeError::Bounds);
        }
        self.updates += 1;
        self.law
            .set_step_seconds(delta_time / collision_steps.max(1) as f32);
        let _guard = system_lock();
        // SAFETY: `system`, `temp` and `jobs` are the pointers `new` stored.
        // `collision_steps` is 6 or the `CollisionStepsAt` result, at least 1.
        // The physics thread holds the lock, so create and destroy do not run.
        // The contact callback reads `law` through the listener user data and
        // does not re-enter this lock.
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
        Ok(())
    }

    fn sample(&self) -> Result<DropSample, NativeError> {
        if self.box_body == BODY_ID_INVALID {
            return Err(NativeError::Body);
        }
        let _guard = system_lock();
        // SAFETY: `box_body` is live until `Drop`. The out-params are locals.
        // The physics thread holds the lock. No index is computed.
        unsafe {
            let mut position = zero_vec();
            let mut rotation = identity_quat();
            let mut velocity = zero_vec();
            let mut angular = zero_vec();
            JPH_BodyInterface_GetPosition(self.bodies, self.box_body, &mut position);
            JPH_BodyInterface_GetRotation(self.bodies, self.box_body, &mut rotation);
            JPH_BodyInterface_GetLinearVelocity(self.bodies, self.box_body, &mut velocity);
            JPH_BodyInterface_GetAngularVelocity(self.bodies, self.box_body, &mut angular);
            Ok(DropSample {
                steps: 0,
                position: [position.x, position.y, position.z],
                velocity: [velocity.x, velocity.y, velocity.z],
                angular: [angular.x, angular.y, angular.z],
                rotation: [rotation.x, rotation.y, rotation.z, rotation.w],
            })
        }
    }

    /// A wood box. `dynamic` is false for the platform. The gravity factor is
    /// the script factor; a static box ignores it.
    fn add_wood_box(
        &mut self,
        half: [f32; 3],
        position: [f32; 3],
        dynamic: bool,
        gravity_factor: f32,
    ) -> Result<usize, NativeError> {
        if self.more_bodies.len() >= 8 {
            return Err(NativeError::Bounds);
        }
        let half_v = JPH_Vec3 {
            x: half[0],
            y: half[1],
            z: half[2],
        };
        let convex = convex_radius(half_v);
        let _guard = system_lock();
        // SAFETY: half extents are the caller's finite box, and the convex
        // radius is the clamped `CreateBoxShape` value. At most eight boxes
        // are stored. The physics thread holds the lock. `Drop` removes the
        // body and destroys the shape.
        let id = unsafe {
            let shape = JPH_BoxShape_Create(&half_v, convex);
            if shape.is_null() {
                return Err(NativeError::Cook);
            }
            let shape = shape.cast();
            self.more_shapes.push(shape);
            if dynamic {
                let volume = JPH_Shape_GetVolume(shape);
                let mass = (volume * SIM_DENSITY * DENSITY_SCALE).max(MIN_DYNAMIC_MASS);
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
                )?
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
                )?
            }
        };
        self.more_bodies.push(HeldBody {
            id,
            dynamic,
            activated: false,
        });
        Ok(self.more_bodies.len() - 1)
    }

    fn activate_more(&mut self) {
        let _guard = system_lock();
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

    fn read_more(&self) -> Result<Vec<(DropSample, bool)>, NativeError> {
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
                    DropSample {
                        steps: 0,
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
}

impl Drop for RegionScene {
    fn drop(&mut self) {
        let _guard = system_lock();
        // SAFETY:
        // Ownership: each pointer was created for this value, and this is the
        // one destroy. Bodies are removed before shapes. The listener is
        // cleared before it is destroyed. The system destroy deletes the three
        // layer tables. Null pointers are skipped.
        // Lifetime: nothing reads the pointers after this call.
        // Threading: `system_lock` is held. The drop runs on the physics thread
        // when the scene was created there; the lock still excludes another
        // create.
        // Bounds: the calls take those pointers, the drop body, the terrain
        // body and each extra body id. They do not index a layer.
        unsafe {
            if !self.bodies.is_null() {
                if self.box_body != BODY_ID_INVALID {
                    JPH_BodyInterface_RemoveAndDestroyBody(self.bodies, self.box_body);
                }
                for held in &self.more_bodies {
                    JPH_BodyInterface_RemoveAndDestroyBody(self.bodies, held.id);
                }
                if self.terrain_body != BODY_ID_INVALID {
                    JPH_BodyInterface_RemoveAndDestroyBody(self.bodies, self.terrain_body);
                }
            }
            if !self.system.is_null() {
                JPH_PhysicsSystem_SetContactListener(self.system, std::ptr::null_mut());
            }
            if !self.listener.is_null() {
                JPH_ContactListener_Destroy(self.listener);
            }
            if !self.box_shape.is_null() {
                JPH_Shape_Destroy(self.box_shape);
            }
            for shape in &self.more_shapes {
                if !shape.is_null() {
                    JPH_Shape_Destroy(*shape);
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
    law: Box<ContactLaw>,
    deterministic: bool,
}

/// Builds the region system. The caller holds [`system_lock`] and has initialised Jolt.
unsafe fn create_region(job_threads: i32) -> Result<CreatedRegion, NativeError> {
    // SAFETY:
    // Ownership: the job system, three layer tables, physics system, scratch
    // allocator and contact listener are allocated here. On a null return the
    // objects still owned are destroyed before the error. The system takes the
    // three filter pointers. The listener's user data is the boxed law, which
    // the caller stores in the scene.
    // Lifetime: `settings` and `physics` are locals. Create and the settings
    // setter copy out of them before they return. The procs static outlives
    // the process.
    // Threading: the caller holds `system_lock` and has called `JPH_Init`.
    // The contact procs are installed once. The callback runs later, on a job
    // thread inside `Update2`, and only reads the law's atomics.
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
    let pair = JPH_ObjectLayerPairFilterTable_Create(REGION_OBJECT_LAYERS);
    if pair.is_null() {
        JPH_JobSystem_Destroy(jobs);
        return Err(NativeError::Layers);
    }
    for a in 0..REGION_OBJECT_LAYERS {
        for b in a..REGION_OBJECT_LAYERS {
            if should_collide(a, b) {
                JPH_ObjectLayerPairFilterTable_EnableCollision(pair, a, b);
            }
        }
    }
    let broad =
        JPH_BroadPhaseLayerInterfaceTable_Create(REGION_OBJECT_LAYERS, REGION_BROAD_PHASE_LAYERS);
    if broad.is_null() {
        JPH_ObjectLayerPairFilter_Destroy(pair);
        JPH_JobSystem_Destroy(jobs);
        return Err(NativeError::Layers);
    }
    for layer in 0..REGION_OBJECT_LAYERS {
        JPH_BroadPhaseLayerInterfaceTable_MapObjectToBroadPhaseLayer(
            broad,
            layer,
            broad_phase(layer),
        );
    }
    let versus = JPH_ObjectVsBroadPhaseLayerFilterTable_Create(
        broad,
        REGION_BROAD_PHASE_LAYERS,
        pair,
        REGION_OBJECT_LAYERS,
    );
    if versus.is_null() {
        JPH_BroadPhaseLayerInterface_Destroy(broad);
        JPH_ObjectLayerPairFilter_Destroy(pair);
        JPH_JobSystem_Destroy(jobs);
        return Err(NativeError::Layers);
    }
    let settings = JPH_PhysicsSystemSettings {
        maxBodies: REGION_MAX_BODIES,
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
        z: GRAVITY_Z,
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
    install_contact_procs();
    let law = Box::new(ContactLaw::new(GRAVITY_Z, slop, share));
    let listener =
        JPH_ContactListener_Create(Box::as_ref(&law) as *const ContactLaw as *mut c_void);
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
        law,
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

unsafe fn add_static_body(
    bodies: *mut JPH_BodyInterface,
    shape: *mut JPH_Shape,
    position: JPH_Vec3,
    friction: f32,
    restitution: f32,
    layer: JPH_ObjectLayer,
) -> Result<JPH_BodyID, NativeError> {
    let rotation = identity_quat();
    let settings =
        JPH_BodyCreationSettings_Create3(shape, &position, &rotation, JPH_MotionType_Static, layer);
    if settings.is_null() {
        return Err(NativeError::Body);
    }
    JPH_BodyCreationSettings_SetFriction(settings, friction);
    JPH_BodyCreationSettings_SetRestitution(settings, restitution);
    let id = JPH_BodyInterface_CreateAndAddBody(bodies, settings, JPH_Activation_DontActivate);
    JPH_BodyCreationSettings_Destroy(settings);
    if id == BODY_ID_INVALID {
        Err(NativeError::Body)
    } else {
        Ok(id)
    }
}

unsafe fn add_dynamic_box(
    bodies: *mut JPH_BodyInterface,
    shape: *mut JPH_Shape,
    position: JPH_Vec3,
    mass: f32,
    gravity_factor: f32,
) -> Result<JPH_BodyID, NativeError> {
    let rotation = identity_quat();
    let settings = JPH_BodyCreationSettings_Create3(
        shape,
        &position,
        &rotation,
        JPH_MotionType_Dynamic,
        LAYER_DYNAMIC,
    );
    if settings.is_null() {
        return Err(NativeError::Body);
    }
    JPH_BodyCreationSettings_SetFriction(settings, BOX_FRICTION);
    JPH_BodyCreationSettings_SetRestitution(settings, BOX_RESTITUTION);
    JPH_BodyCreationSettings_SetLinearDamping(settings, LINEAR_DAMPING);
    JPH_BodyCreationSettings_SetAngularDamping(settings, ANGULAR_DAMPING);
    JPH_BodyCreationSettings_SetGravityFactor(settings, gravity_factor);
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
    if id == BODY_ID_INVALID {
        return Err(NativeError::Body);
    }
    JPH_BodyInterface_SetMotionQuality(bodies, id, JPH_MotionQuality_Discrete);
    Ok(id)
}

fn install_contact_procs() {
    static INSTALL: Once = Once::new();
    INSTALL.call_once(|| {
        // SAFETY:
        // Ownership: `PROCS` is a process static. `SetProcs` copies the
        // function pointers into joltc. Validate stays null, which is the
        // cleared proc `Initialize` writes.
        // Lifetime: the static outlives every listener.
        // Threading: `Once` runs this once, before a listener is published.
        // Bounds: the table has four slots. Two are set and two stay null.
        unsafe {
            JPH_ContactListener_SetProcs(&CONTACT_PROCS);
        }
    });
}

static CONTACT_PROCS: JPH_ContactListener_Procs = JPH_ContactListener_Procs {
    OnContactValidate: None,
    OnContactAdded: Some(on_contact),
    OnContactPersisted: Some(on_contact),
    OnContactRemoved: None,
};

/// `CombineMaterials` plus `BounceFromTheSurface` for the two bodies in the drop.
/// The contact report itself stays on the contacts row.
unsafe extern "C" fn on_contact(
    user_data: *mut c_void,
    body1: *const JPH_Body,
    body2: *const JPH_Body,
    manifold: *const JPH_ContactManifold,
    settings: *mut JPH_ContactSettings,
) {
    if user_data.is_null()
        || body1.is_null()
        || body2.is_null()
        || manifold.is_null()
        || settings.is_null()
    {
        return;
    }
    // SAFETY:
    // Ownership: `user_data` is the `ContactLaw` boxed in the scene that
    // created this listener. The scene destroys the listener before the box.
    // Lifetime: the callback runs only inside `Update2` on that scene.
    // Threading: the law fields are atomics. The bodies and the manifold are
    // the ones Jolt passed for this contact, and the writes are the two
    // combined material fields Jolt asked the listener to fill.
    // Bounds: a point is read only when the manifold says its count is at
    // least 1, and the index is 0.
    let law = &*user_data.cast::<ContactLaw>();
    let f1 = JPH_Body_GetFriction(body1);
    let r1 = JPH_Body_GetRestitution(body1);
    let f2 = JPH_Body_GetFriction(body2);
    let r2 = JPH_Body_GetRestitution(body2);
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
    let g1 = if dynamic1 { 1.0 } else { 0.0 };
    let g2 = if dynamic2 { 1.0 } else { 0.0 };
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

/// `ShouldCollide`, including the phantom, parked and moving-static rewrites.
fn should_collide(mut a: JPH_ObjectLayer, mut b: JPH_ObjectLayer) -> bool {
    if a == LAYER_AVATAR_QUERY || b == LAYER_AVATAR_QUERY || a == LAYER_PARKED || b == LAYER_PARKED
    {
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
fn collision_steps_at(step_rate: f32) -> i32 {
    if step_rate > 0.0 {
        let ratio = 60.0_f32 / step_rate - 0.001;
        (f64::from(ratio).ceil() as i32).max(2)
    } else {
        6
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

fn convex_radius(half: JPH_Vec3) -> f32 {
    let min_half = half.x.min(half.y).min(half.z);
    0.0_f32.max(DEFAULT_CONVEX_RADIUS.min(min_half * 0.1))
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
                position: position.map(|slot| slot.expect("position")),
                velocity: velocity.map(|slot| slot.expect("velocity")),
                angular: angular.map(|slot| slot.expect("angular")),
                rotation: rotation.map(|slot| slot.expect("rotation")),
            });
        }
        out
    }

    fn assert_poses(label: &str, got: &[DropSample], want: &[RecordedPose], calls: &[String]) {
        assert_eq!(
            got.len(),
            want.len(),
            "{label} sample count\n{}",
            calls.join("\n")
        );
        for (index, (sample, recorded)) in got.iter().zip(want).enumerate() {
            let fields = [
                ("steps", sample.steps as u32, recorded.steps as u32),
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

        let record_count = recorded.len();
        let matched_count = matched.len();
        let physics = crate::thread::Physics::for_frame(0.0909).expect("physics thread");
        let (rate0, calls0) = physics
            .on_thread(move || RegionScene::stepped_drop(0.0, record_count))
            .expect("rate 0 thread")
            .expect("rate 0 scene");
        assert_poses("record", &rate0, &recorded, &calls0);

        let (rate45, calls45) = physics
            .on_thread(move || RegionScene::stepped_drop(45.0, matched_count))
            .expect("45 Hz thread")
            .expect("45 Hz scene");
        assert_poses("matched", &rate45, &matched, &calls45);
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
                let mut scene = RegionScene::new()?;
                work(&mut scene)
            })
            .expect("physics thread")
            .expect("scene")
    }

    fn step_more(scene: &mut RegionScene, heartbeats: usize) -> Vec<Vec<(DropSample, bool)>> {
        let heartbeat = (1.0 / HEARTBEAT_HZ) as f32;
        let mut out = Vec::with_capacity(heartbeats);
        for _ in 0..heartbeats {
            scene.activate_more();
            scene.update(heartbeat, 6).expect("step");
            out.push(scene.read_more().expect("read"));
        }
        out
    }

    fn bits3(sample: &DropSample) -> ([u32; 3], [u32; 3]) {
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
            scene.set_height_map(&level_map(10.0))?;
            let boxes = [(40.0_f32, 1.0_f32), (96.0, 0.5), (160.0, 0.0)];
            for (x, factor) in boxes {
                scene.add_wood_box([0.5, 0.5, 0.5], [x, 64.0, 40.0], true, factor)?;
            }
            let mut samples = vec![scene.read_more()?];
            samples.extend(step_more(scene, 2));
            Ok(samples)
        });
        let expect = [
            (0x4220_0000, 0x4280_0000, 0x4220_0000, 0, 0, 0),
            (0x4220_0000, 0x4280_0000, 0x421F_CFA1, 0, 0, 0xBF63_FC4E),
            (0x4220_0000, 0x4280_0000, 0x421F_4C71, 0, 0, 0xBFE3_C749),
            (0x42C0_0000, 0x4280_0000, 0x4220_0000, 0, 0, 0),
            (0x42C0_0000, 0x4280_0000, 0x421F_E7D0, 0, 0, 0xBEE3_FC4E),
            (0x42C0_0000, 0x4280_0000, 0x421F_A638, 0, 0, 0xBF63_C749),
            (0x4320_0000, 0x4280_0000, 0x4220_0000, 0, 0, 0),
            (0x4320_0000, 0x4280_0000, 0x4220_0000, 0, 0, 0),
            (0x4320_0000, 0x4280_0000, 0x4220_0000, 0, 0, 0),
        ];
        for (step, bodies) in falling.iter().enumerate() {
            for (body, sample) in bodies.iter().enumerate() {
                let (pos, vel) = bits3(&sample.0);
                let want = expect[body * 3 + step];
                assert_eq!(
                    (pos[0], pos[1], pos[2], vel[0], vel[1], vel[2]),
                    want,
                    "falling body {body} step {step}"
                );
            }
        }

        let ground = run_scene(move |scene| {
            scene.set_height_map(&level_map(25.0))?;
            scene.update(heartbeat, 6)?;
            scene.add_wood_box([0.25, 0.25, 0.25], [128.0, 128.0, 26.25], true, 1.0)?;
            Ok(step_more(scene, 42))
        });
        let (sleep_pos, sleep_vel) = bits3(&ground[41][0].0);
        assert!(!ground[41][0].1, "ground still awake at the sleep sample");
        assert_eq!(sleep_pos, [0x4300_0000, 0x4300_0000, 0x41CA_0005]);
        assert_eq!(sleep_vel, [0, 0, 0]);

        let platform = run_scene(move |scene| {
            scene.set_height_map(&level_map(25.0))?;
            scene.update(heartbeat, 6)?;
            scene.add_wood_box([1.5, 1.5, 0.25], [128.0, 128.0, 27.75], false, 1.0)?;
            scene.add_wood_box([0.25, 0.25, 0.25], [128.0, 128.0, 29.25], true, 1.0)?;
            Ok(step_more(scene, 47))
        });
        let (plat_pos, plat_vel) = bits3(&platform[46][0].0);
        assert!(
            !platform[46][0].1,
            "platform box still awake at the sleep sample"
        );
        assert_eq!(plat_pos, [0x4300_0000, 0x4300_0000, 0x41E2_0000]);
        assert_eq!(plat_vel, [0, 0, 0]);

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
        let (end_pos, end_vel) = bits3(&slope[65][0].0);
        assert!(!slope[65][0].1, "slope box still awake");
        assert_eq!(end_pos, [0x429E_49BF, 0x42FF_B8B8, 0x4191_52BA]);
        assert_eq!(end_vel, [0, 0, 0]);
    }
}
