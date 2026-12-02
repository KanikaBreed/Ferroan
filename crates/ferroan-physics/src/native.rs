// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later
//
// `FlagWorld` is ported from
//   Source/OpenSim.Region.PhysicsModules.Jolt.Backend/JoltPhysicsBackend.cs
//   (ShouldCollide and the layer tables in Initialize,
//    contact added 1425-1439, the continuing-contact gate 1628-1635,
//    one Update2 of the collision slices 5150-5174)
//   and
//   Source/OpenSim.Region.PhysicsModules.Jolt/JoltScene.cs
//   (Simulate and SimulateSubsteps, contact gather 3135-3154,
//    distinct pairs 3295-3309)
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4.
// That portion remains available under MPL-2.0 (Copyright (c) 2026 Legion Builds).
// The C# source is not copied.

//! The Jolt bind: one physics system, created and destroyed.
//!
//! Pin8's backend calls `Foundation.Init(false)` and then builds a
//! `PhysicsSystem` from three layer tables (`JoltPhysicsBackend.cs`). Precision
//! here is the same single-precision native: the `double-precision` feature is
//! not enabled. The one-layer system is the bind's smoke test. [`FlagWorld`]
//! is the region's ten-layer matrix, used by the create-time body step.

use std::error::Error;
use std::ffi::c_void;
use std::fmt;
use std::panic::AssertUnwindSafe;
use std::sync::{Mutex, MutexGuard, Once, OnceLock, PoisonError};

use oxijolt_sys::{
    JPH_Activation_DontActivate, JPH_Body, JPH_Body_GetID, JPH_BodyCreationSettings_Create3,
    JPH_BodyCreationSettings_Destroy, JPH_BodyCreationSettings_SetIsSensor,
    JPH_BodyCreationSettings_SetLinearDamping, JPH_BodyInterface, JPH_BodyInterface_ActivateBody,
    JPH_BodyInterface_CreateAndAddBody, JPH_BodyInterface_GetLinearVelocity,
    JPH_BodyInterface_GetPosition, JPH_BodyInterface_IsActive,
    JPH_BodyInterface_RemoveAndDestroyBody, JPH_BoxShape_Create,
    JPH_BroadPhaseLayerInterface_Destroy, JPH_BroadPhaseLayerInterfaceTable_Create,
    JPH_BroadPhaseLayerInterfaceTable_MapObjectToBroadPhaseLayer, JPH_CollideShapeResult,
    JPH_ContactListener, JPH_ContactListener_Create, JPH_ContactListener_Destroy,
    JPH_ContactListener_Procs, JPH_ContactListener_SetProcs, JPH_ContactManifold,
    JPH_ContactSettings, JPH_Init, JPH_JobSystem, JPH_JobSystem_Destroy,
    JPH_JobSystemThreadPool_Create, JPH_MotionType_Dynamic, JPH_MotionType_Kinematic,
    JPH_MotionType_Static, JPH_ObjectLayerPairFilter_Destroy,
    JPH_ObjectLayerPairFilterTable_Create, JPH_ObjectLayerPairFilterTable_EnableCollision,
    JPH_ObjectVsBroadPhaseLayerFilter_Destroy, JPH_ObjectVsBroadPhaseLayerFilterTable_Create,
    JPH_PhysicsSystem, JPH_PhysicsSystem_Create, JPH_PhysicsSystem_Destroy,
    JPH_PhysicsSystem_GetBodyInterface, JPH_PhysicsSystem_SetContactListener,
    JPH_PhysicsSystem_SetGravity, JPH_PhysicsSystem_Update2, JPH_PhysicsSystemSettings,
    JPH_PhysicsUpdateError_None, JPH_Quat, JPH_RVec3, JPH_Shape, JPH_Shape_Destroy,
    JPH_SubShapeIDPair, JPH_SubShapeIDPair_GetBody1ID, JPH_SubShapeIDPair_GetBody2ID,
    JPH_TempAllocator, JPH_TempAllocator_Create, JPH_TempAllocator_Destroy, JPH_ValidateResult,
    JPH_ValidateResult_AcceptAllContactsForThisBodyPair, JPH_Vec3, JobSystemThreadPoolConfig,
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
}

impl fmt::Display for NativeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Init => f.write_str("JPH_Init failed"),
            Self::Layers => f.write_str("Jolt layer table creation failed"),
            Self::System => f.write_str("Jolt physics system creation failed"),
            Self::OffThread => f.write_str("Jolt was called off the physics thread"),
            Self::Refused(refusal) => write!(f, "physics system create was refused: {refusal}"),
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

/// Ten object layers, the same count as `PhysicsLayer`.
const REGION_LAYERS: u32 = 10;
const REGION_BROAD: u32 = 3;
const LAYER_TERRAIN: u32 = 0;
const LAYER_STATIC: u32 = 1;
const LAYER_DYNAMIC: u32 = 2;
const LAYER_SENSOR: u32 = 4;
const LAYER_PHANTOM: u32 = 7;
const LAYER_MOVING_STATIC: u32 = 8;
const LAYER_QUERY: u32 = 6;
const LAYER_PARKED: u32 = 9;
const BROAD_NON_MOVING: u8 = 0;
const BROAD_MOVING: u8 = 1;
const BROAD_SENSOR: u8 = 2;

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
}

/// Pose, linear velocity and whether the body is in the active set.
pub(crate) struct BodyPose {
    pub position: [f32; 3],
    pub velocity: [f32; 3],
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

/// The region's physics system for the create-time body step.
///
/// Ported from `JoltPhysicsBackend` `ShouldCollide` and the layer tables in
/// `Initialize`, the contact callbacks, and from `JoltScene.Simulate` /
/// `SimulateSubsteps`, at Tranquillity `41f18f983bb2bfc82e033fed410d361ba57d5aa4`.
/// The C# source is not copied. This type owns the system, the job pool, the
/// scratch allocator and the contact listener. The caller is the physics thread.
pub(crate) struct FlagWorld {
    system: *mut JPH_PhysicsSystem,
    bodies: *mut JPH_BodyInterface,
    temp: *mut JPH_TempAllocator,
    jobs: *mut JPH_JobSystem,
    listener: *mut JPH_ContactListener,
    /// Heap address passed to the listener. Moving this value does not move it.
    contacts: Box<ContactLog>,
}

// SAFETY:
// Ownership: the five pointers belong to this value. The contact log is a
// `Box` whose heap address the listener holds. Moving the value moves that
// ownership and does not move the log. Nothing else holds the pointers.
// Lifetime: they stay valid until `Drop`, which clears the listener before
// destroying the system.
// Threading: the value is created on the physics thread and used only there
// after the engine has moved onto that thread. Job workers touch the log
// only during `step`, through the listener. The value is not shared.
// `Send` lets the still-unopened owner move with the engine. It is not `Sync`.
// Bounds: no index is taken here.
unsafe impl Send for FlagWorld {}

impl FlagWorld {
    /// Creates a system that can hold `max_bodies` bodies. Gravity is along Z.
    pub(crate) fn open(max_bodies: u32, gravity_z: f32) -> Result<Self, NativeError> {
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
        // user data is the heap address of the contact log, which holds at
        // most `CONTACT_CAP` reports.
        unsafe { open_world(max_bodies, gravity_z) }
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
        self.contacts.forget(id);
    }

    /// Records whether this body wants contact events. A continuing contact
    /// is kept only when one side does.
    pub(crate) fn watch_contact(&mut self, id: u32, wants: bool) {
        if id == INVALID_BODY {
            return;
        }
        self.contacts.watch(id, wants);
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
        let _ = self.contacts.drain();
        // SAFETY:
        // Ownership: the system, scratch allocator and job pool belong to this
        // value. The step does not take them.
        // Lifetime: all three live until `Drop`. The contact log outlives this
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
        self.contacts.drain()
    }

    /// Position, linear velocity and the active flag. An invalid id is still.
    pub(crate) fn pose(&self, id: u32) -> BodyPose {
        if id == INVALID_BODY {
            return BodyPose {
                position: [0.0; 3],
                velocity: [0.0; 3],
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
            JPH_BodyInterface_GetPosition(self.bodies, id, &mut position);
            JPH_BodyInterface_GetLinearVelocity(self.bodies, id, &mut velocity);
            let active = JPH_BodyInterface_IsActive(self.bodies, id);
            BodyPose {
                position: [position.x, position.y, position.z],
                velocity: [velocity.x, velocity.y, velocity.z],
                active,
            }
        }
    }
}

impl Drop for FlagWorld {
    fn drop(&mut self) {
        let _guard = system_lock();
        // SAFETY:
        // Ownership: the pointers were created in `open` and this is the one
        // destroy. The listener is cleared before the system, so a destroy
        // does not call back into the log. The system destroys its bodies
        // and the layer tables. The body interface is not destroyed on its own.
        // Lifetime: the pointers are not used after these calls. The log is
        // dropped after them.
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

/// joltc contact procs. One process-wide table. Each listener carries its own log.
static CONTACT_PROCS: JPH_ContactListener_Procs = JPH_ContactListener_Procs {
    OnContactValidate: Some(on_contact_validate),
    OnContactAdded: Some(on_contact_added),
    OnContactPersisted: Some(on_contact_persisted),
    OnContactRemoved: Some(on_contact_removed),
};

static CONTACT_PROCS_ONCE: Once = Once::new();

fn install_contact_procs() {
    CONTACT_PROCS_ONCE.call_once(|| {
        // SAFETY:
        // Ownership: `CONTACT_PROCS` is a static of function pointers. joltc copies it.
        // Lifetime: the static outlives every listener.
        // Threading: `Once` runs this on one thread before any listener is created.
        // Bounds: four procedure slots, all filled.
        unsafe { JPH_ContactListener_SetProcs(&CONTACT_PROCS) }
    });
}

/// Accept every contact. The default does not change which pairs the solver keeps.
///
/// # Safety
/// Joltc calls this with the listener's user data. The arguments are not read.
unsafe extern "C" fn on_contact_validate(
    _user: *mut c_void,
    _body1: *const JPH_Body,
    _body2: *const JPH_Body,
    _base_offset: *const JPH_RVec3,
    _collision_result: *const JPH_CollideShapeResult,
) -> JPH_ValidateResult {
    JPH_ValidateResult_AcceptAllContactsForThisBodyPair
}

/// A contact added during `Update2`.
///
/// # Safety
/// `user` is the heap address of the `ContactLog` stored in the `FlagWorld`
/// that created this listener. `body1` and `body2` are live for this call.
unsafe extern "C" fn on_contact_added(
    user: *mut c_void,
    body1: *const JPH_Body,
    body2: *const JPH_Body,
    _manifold: *const JPH_ContactManifold,
    _settings: *mut JPH_ContactSettings,
) {
    // SAFETY: joltc passes this listener's user data and the two live bodies.
    unsafe { push_contact(user, body1, body2, PHASE_BEGIN) }
}

/// A contact that was already touching.
///
/// # Safety
/// As for [`on_contact_added`].
unsafe extern "C" fn on_contact_persisted(
    user: *mut c_void,
    body1: *const JPH_Body,
    body2: *const JPH_Body,
    _manifold: *const JPH_ContactManifold,
    _settings: *mut JPH_ContactSettings,
) {
    // SAFETY: joltc passes this listener's user data and the two live bodies.
    unsafe { push_contact(user, body1, body2, PHASE_PERSIST) }
}

/// A contact that separated, or a body that was removed.
///
/// # Safety
/// `user` is a live `ContactLog` as for [`on_contact_added`]. `pair` is joltc's
/// pair, live for this call.
unsafe extern "C" fn on_contact_removed(user: *mut c_void, pair: *const JPH_SubShapeIDPair) {
    if user.is_null() || pair.is_null() {
        return;
    }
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
    // SAFETY: `user` is the listener's live contact log, as for the added callback.
    unsafe { note_contact(user, a, b, PHASE_END) }
}

/// # Safety
/// `user` is a live `ContactLog`. `body1` and `body2` are non-null and live for this call.
#[allow(unsafe_op_in_unsafe_fn)]
unsafe fn push_contact(
    user: *mut c_void,
    body1: *const JPH_Body,
    body2: *const JPH_Body,
    phase: u8,
) {
    if user.is_null() || body1.is_null() || body2.is_null() {
        return;
    }
    // SAFETY:
    // Ownership: `GetID` does not take the body.
    // Lifetime: both bodies are live for this callback.
    // Threading: a job worker may be the caller.
    // Bounds: the ids are body ids, not indexes.
    let (a, b) = unsafe { (JPH_Body_GetID(body1), JPH_Body_GetID(body2)) };
    // SAFETY: `user` is the listener's live contact log. The ids were just read.
    unsafe { note_contact(user, a, b, phase) }
}

/// # Safety
/// `user` is the heap address of a live `ContactLog`.
#[allow(unsafe_op_in_unsafe_fn)]
unsafe fn note_contact(user: *mut c_void, a: u32, b: u32, phase: u8) {
    // SAFETY:
    // Ownership: the log is owned by `FlagWorld` and is not moved.
    // Lifetime: the listener is cleared before the log is dropped.
    // Threading: workers call this only during `Update2`. The physics thread
    // does not hold the log mutex across that call.
    // Bounds: `push` stops at `CONTACT_CAP`.
    let log = unsafe { &*user.cast::<ContactLog>() };
    if std::panic::catch_unwind(AssertUnwindSafe(|| log.push(a, b, phase))).is_err() {
        std::process::abort();
    }
}

/// `ShouldCollide`. Query and parked layers never collide. A phantom touches
/// terrain only. Moving-static uses the static row.
fn should_collide(mut left: u32, mut right: u32) -> bool {
    if left == LAYER_QUERY || right == LAYER_QUERY || left == LAYER_PARKED || right == LAYER_PARKED
    {
        return false;
    }
    if left == LAYER_PHANTOM || right == LAYER_PHANTOM {
        return left == LAYER_TERRAIN || right == LAYER_TERRAIN;
    }
    if left == LAYER_MOVING_STATIC {
        left = LAYER_STATIC;
    }
    if right == LAYER_MOVING_STATIC {
        right = LAYER_STATIC;
    }
    if left > right {
        std::mem::swap(&mut left, &mut right);
    }
    matches!(
        (left, right),
        (LAYER_TERRAIN, LAYER_DYNAMIC)
            | (LAYER_TERRAIN, 3)
            | (LAYER_TERRAIN, 5)
            | (LAYER_STATIC, LAYER_DYNAMIC)
            | (LAYER_STATIC, 3)
            | (LAYER_STATIC, LAYER_SENSOR)
            | (LAYER_STATIC, 5)
            | (LAYER_DYNAMIC, LAYER_DYNAMIC)
            | (LAYER_DYNAMIC, 3)
            | (LAYER_DYNAMIC, LAYER_SENSOR)
            | (LAYER_DYNAMIC, 5)
            | (3, 3)
            | (3, LAYER_SENSOR)
            | (3, 5)
    )
}

fn broad_phase(layer: u32) -> u8 {
    match layer {
        LAYER_TERRAIN | LAYER_STATIC => BROAD_NON_MOVING,
        LAYER_SENSOR => BROAD_SENSOR,
        _ => BROAD_MOVING,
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
#[allow(unsafe_op_in_unsafe_fn)]
unsafe fn open_world(max_bodies: u32, gravity_z: f32) -> Result<FlagWorld, NativeError> {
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
    let bodies = JPH_PhysicsSystem_GetBodyInterface(system);
    if bodies.is_null() {
        JPH_TempAllocator_Destroy(temp);
        JPH_PhysicsSystem_Destroy(system);
        JPH_JobSystem_Destroy(jobs);
        return Err(NativeError::System);
    }
    let contacts = Box::new(ContactLog::new());
    let user = (&*contacts as *const ContactLog)
        .cast_mut()
        .cast::<c_void>();
    install_contact_procs();
    let listener = JPH_ContactListener_Create(user);
    if listener.is_null() {
        JPH_TempAllocator_Destroy(temp);
        JPH_PhysicsSystem_Destroy(system);
        JPH_JobSystem_Destroy(jobs);
        return Err(NativeError::System);
    }
    JPH_PhysicsSystem_SetContactListener(system, listener);
    Ok(FlagWorld {
        system,
        bodies,
        temp,
        jobs,
        listener,
        contacts,
    })
}

/// Adds one box. The caller is the physics thread and `bodies` is live.
///
/// The caller's `unsafe` block documents this function. The operations stay
/// inside the `unsafe fn` rather than in a second block.
#[allow(unsafe_op_in_unsafe_fn)]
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
    let rotation = JPH_Quat {
        x: 0.0,
        y: 0.0,
        z: 0.0,
        w: 1.0,
    };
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
    if body.sensor {
        JPH_BodyCreationSettings_SetIsSensor(settings, true);
    }
    if body.motion != 0 && body.damping.is_finite() {
        JPH_BodyCreationSettings_SetLinearDamping(settings, body.damping);
    }
    let id = JPH_BodyInterface_CreateAndAddBody(bodies, settings, JPH_Activation_DontActivate);
    JPH_BodyCreationSettings_Destroy(settings);
    JPH_Shape_Destroy(shape as *mut JPH_Shape);
    id
}

/// `0.max(0.05.min(min_half * 0.1))`.
fn convex_radius(half: [f32; 3]) -> f32 {
    let min_half = half[0].min(half[1]).min(half[2]);
    let scaled = min_half * 0.1;
    if scaled.is_finite() {
        scaled.clamp(0.0, 0.05)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_physics_system_is_created_and_dropped() {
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

    #[test]
    fn contact_log_keeps_a_new_contact_and_drops_past_the_cap() {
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
}
