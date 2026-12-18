// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The physics thread and its request queue.
//!
//! Pin8 takes `_simLock` for the whole step and for every query
//! (`JoltPhysicsBackend.cs` 4583–4597). A query issued during the step waits
//! for it. Ferroan does not put Jolt calls on the frame thread ([D6]). The
//! frame posts one heartbeat and reads the pose only after that reply.
//! [`Physics::sample`] is the `TryGetBodyState` read (`JoltPhysicsBackend.cs`
//! 2972–2994, called from `JoltPrim.cs` 932 and `JoltScene.CarryRidersOfChild`
//! 3505): a sample posted during the step waits until the step finishes and
//! returns the post-step state. Cached pose reads, the `JoltPrim.Position`
//! equivalent (`JoltPrim.cs` 1046–1048), must never go through `sample`. They
//! return the last drained pose and do not wait. Shutdown answers every
//! request already queued and does not join the thread.
//!
//! The depth is [`REQUEST_QUEUE`], the same 256 as `region.scene-inbound`.
//! A caller past that bound is refused and does not wait. Script rays, the
//! arrival ray, and body create and remove are requests on this queue. The
//! viewer camera ray is a separate channel, [`crate::CAMERA_RAY_BACKLOG`].
//! A request past that bound is a miss and is not queued. The heartbeat
//! drains that channel before the step. The frame's heartbeat is not on the
//! request queue. It has a one-deep path the thread serves first,
//! so rays waiting on the queue cannot refuse it, as Pin8's `Simulate` always
//! runs. Rays and bodies the frame held for that simulate are drained before
//! the step, including when the step count is zero (`JoltScene.cs` 2802–2811
//! and 3107–3118). The stock scenario places the drop box and caches the pose
//! read after the backend step (P3.64). An ordinary region leaves that box
//! absent. A zero-step reply keeps the cached pose. Avatars stay on the
//! stand-in until P3.76.

use std::cell::Cell;
use std::error::Error;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender, TrySendError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use ferroan_config::Config;
use ferroan_diag::{Kind, PHYSICS_CAMERA_RAY_BACKLOG, PHYSICS_REQUEST_QUEUE, refuse};

use crate::camera_ray::{
    CAMERA_RAY_BACKLOG, CameraRay, CameraReply, CastLimits, PendingRay, queue_miss,
};

use crate::dilation::DilationWindow;
use crate::jolt_config::{self, BasicForces, JoltLoad};
use crate::native::{NativeError, PhysicsSystem, RegionScene, SceneBodyState, SceneSettings};
use crate::substep::SubstepAccumulator;

/// The step-up gate read-out as a plain tuple — verdict, character position,
/// ground state, ground body id, supported flag. Q148's test-only plumbing:
/// `Physics::scene_character_step_up_gate` destructures the `GateReadout` in
/// the native module into this, so the test type never leaves that module.
/// The alias is the name clippy's `type_complexity` asks for on the method's
/// signature; it is private and `#[cfg(test)]`, and no struct crosses.
#[cfg(test)]
type StepUpGateReadout = (bool, [f32; 3], u8, u32, bool);

/// The size read-out as a plain tuple — capsule half-height, capsule radius,
/// supporting radius, the record's mass, the controller's mass, the stand
/// half, the marker's body id, the marker's handle, the user data, the
/// controller's id and the supporting plane's distance. Q151's test-only
/// plumbing, on the step-up gate's precedent:
/// `Physics::scene_character_shape` destructures the native module's
/// `SceneCharacterShape` into this, so the test type never leaves that module.
#[cfg(test)]
type SizeReadout = (f32, f32, f32, f32, f32, f32, u32, u32, u32, u32, f32);

/// The position read-out as a plain tuple — the controller's position, its
/// rotation, its own linear velocity and its raw ground body id. Q150's
/// test-only plumbing, on the size read-out's precedent:
/// `Physics::scene_character_pose` destructures the native module's
/// `PoseReadout` into this, so the test type never leaves that module.
#[cfg(test)]
type PoseReadout = ([f32; 3], [f32; 4], [f32; 3], u32);

/// Drop start `(128, 128, 30.5)`. `fixtures/jolt-record/drop`.
const STOCK_START: [f32; 3] = [128.0, 128.0, 30.5];
/// Half extent of the 1 m drop box (`Harness.cs` `AddBox` size `(1, 1, 1)`).
const STOCK_HALF: [f32; 3] = [0.5, 0.5, 0.5];

/// Waiting requests on the physics thread. Same depth as `region.scene-inbound`.
pub const REQUEST_QUEUE: usize = 256;

std::thread_local! {
    static OWNER: Cell<bool> = const { Cell::new(false) };
}

/// The calling thread is the one started by [`Physics::start`].
pub(crate) fn on_physics_thread() -> bool {
    OWNER.with(|flag| flag.get())
}

fn enter_owner() {
    OWNER.with(|flag| flag.set(true));
}

/// Sets the physics-thread flag for a test and clears it on drop.
#[cfg(test)]
pub(crate) struct OwnerGuard;

#[cfg(test)]
impl OwnerGuard {
    pub(crate) fn enter() -> Self {
        enter_owner();
        Self
    }
}

#[cfg(test)]
impl Drop for OwnerGuard {
    fn drop(&mut self) {
        OWNER.with(|flag| flag.set(false));
    }
}

/// The physics thread did not start.
#[derive(Debug)]
pub struct SpawnError;

impl fmt::Display for SpawnError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("physics thread did not start")
    }
}

impl Error for SpawnError {}

/// The caller was not given a physics answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// [`REQUEST_QUEUE`] requests were already waiting. The caller did not wait.
    Full,
    /// The native simulation could not advance.
    Simulation,
    /// The thread is gone. The caller did not stay blocked.
    Stopped,
    /// The body's table is at `physics.max-bodies`. Nothing was stored.
    Capacity,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Simulation => "native simulation update failed",
            Self::Full => "physics request queue is full",
            Self::Stopped => "physics thread has stopped",
            Self::Capacity => "physics body table is full",
        })
    }
}

impl Error for Refusal {}

/// One heartbeat the physics thread has finished.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Step {
    /// Physics steps this heartbeat. From [`SubstepAccumulator`] when the
    /// effective rate is above zero, otherwise one step, as `Simulate` does
    /// when `_substeps` is null (`JoltScene.cs` 2795–2833).
    pub count: i32,
    /// Steps taken since the thread started.
    pub total_steps: i64,
    /// The rate [`JoltLoad::effective_step_rate`] stored at start.
    pub effective_rate: f32,
    /// The heartbeat passed to [`jolt_config::load`]. Not `[Startup] FrameTime`.
    pub heartbeat_seconds: f32,
    /// [`DilationWindow::time_dilation`] after this heartbeat, as bits.
    pub time_dilation_bits: u32,
    /// The drop box after this heartbeat, when the stock scenario placed one.
    /// Absent on an ordinary region.
    pub stock_box: Option<StockBox>,
}

/// The pose after the latest heartbeat reply. The stock box is absent until
/// the first reply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pose {
    /// A heartbeat has been answered.
    pub ready: bool,
    /// [`Step::count`] of that heartbeat. Zero when none has finished.
    pub last_count: i32,
    /// [`Step::total_steps`] after that heartbeat.
    pub total_steps: i64,
    /// [`Step::time_dilation_bits`]. Full dilation until the second heartbeat.
    pub time_dilation_bits: u32,
    /// The stock drop box. Absent until a heartbeat has been answered.
    pub stock_box: Option<StockBox>,
}

/// The drop box carried on a heartbeat reply.
///
/// Position and velocity are the bits read from the body after the backend
/// step. A later sample returns this same value. A zero-step reply repeats
/// it. The pre-contact samples are compared with the drop recording. The
/// engine contact is P3.66.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StockBox {
    /// World position, as `f32` bits.
    pub position_bits: [u32; 3],
    /// Linear velocity, as `f32` bits.
    pub velocity_bits: [u32; 3],
}

/// A script ray answered on the physics thread.
///
/// The script `llCastRay` cast is a later row, so this misses. Pin8 `RayCast`
/// returns no hit when `_system` is null (`JoltPhysicsBackend.cs`
/// 4604–4605). The arrival landing ray answers [`crate::LandingHit`]s through
/// [`Physics::arrival_ray`] instead (Q154).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RayReply {
    pub hit: bool,
}

/// Work `Simulate` drains before the step (`JoltScene.cs` 2802–2811).
///
/// A ray is answered before the step. A body is inserted before the step
/// and its reply is the view after that step. This owner does not cast, so
/// the ray misses. The cast is a later row.
#[derive(Debug)]
pub enum HeldWork {
    /// One script ray waiting for this simulate.
    Ray(Sender<Result<RayReply, Refusal>>),
    /// One body waiting to be inserted before this simulate's step.
    Body {
        /// The body `StepOwner::insert` stores.
        placed: crate::body_flags::PlacedBody,
        /// The view after the step, or the refusal if the table did not take it.
        reply: Sender<Result<crate::body_flags::StepView, Refusal>>,
    },
}

/// What a heartbeat answers: the step, or the refusal and any held work the
/// thread never took.
type HeartbeatReply = Result<Step, (Refusal, Vec<HeldWork>)>;

/// A heartbeat's held work and its reply, kept together.
///
/// A heartbeat can be posted into the one-deep slot after the thread's last
/// drain and before its receiver is dropped. The receiver then drops the job
/// unanswered. Dropping this guard unanswered hands the held work back as
/// [`Refusal::Stopped`], so the caller gets it back as when the post itself
/// misses the thread.
struct HeldReply {
    held: Vec<HeldWork>,
    reply: Option<Sender<HeartbeatReply>>,
}

impl HeldReply {
    fn new(held: Vec<HeldWork>, reply: Sender<HeartbeatReply>) -> Self {
        Self {
            held,
            reply: Some(reply),
        }
    }

    /// The held work, for the thread to answer. A later drop returns nothing.
    fn take_held(&mut self) -> Vec<HeldWork> {
        std::mem::take(&mut self.held)
    }

    /// Answers the heartbeat. Held work was taken by the thread.
    fn answer(mut self, result: Result<Step, Refusal>) {
        if let Some(reply) = self.reply.take() {
            let _ = reply.send(result.map_err(|refusal| (refusal, Vec::new())));
        }
    }

    /// The held work of a job the caller got back unsent. Nothing is answered.
    fn reclaim(mut self) -> Vec<HeldWork> {
        self.reply = None;
        self.take_held()
    }
}

impl Drop for HeldReply {
    fn drop(&mut self) {
        if let Some(reply) = self.reply.take() {
            let _ = reply.send(Err((Refusal::Stopped, self.take_held())));
        }
    }
}

/// A body create or remove answered on the physics thread.
///
/// A create with no descriptor changes nothing. A placed body is stored on
/// the step owner and `changed` is true.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BodyReply {
    pub changed: bool,
}

enum Job {
    Heartbeat {
        frame_seconds: f64,
        hold: Option<Hold>,
        /// The held list, drained before the step, and the reply. Empty for
        /// a heartbeat with nothing held.
        reply: HeldReply,
    },
    Sample {
        reply: Sender<Result<Pose, Refusal>>,
    },
    ScriptRay {
        reply: Sender<Result<RayReply, Refusal>>,
    },
    /// One arrival landing ray, answered by the crate's landing cast (Q154):
    /// the start, the length and the hit count `MakeRootAgent` asks for.
    ArrivalRay {
        origin: [f32; 3],
        length: f32,
        count: u32,
        reply: Sender<Result<Vec<crate::LandingHit>, Refusal>>,
    },
    /// One rez placement ray, answered by the crate's rez cast (Q155): the
    /// start, the direction and the length `GetNewRezLocation` casts, and the
    /// hit count its `physcount` asks for.
    RezRay {
        origin: [f32; 3],
        direction: [f32; 3],
        length: f32,
        count: u32,
        reply: Sender<Result<Vec<crate::RezHit>, Refusal>>,
    },
    /// The four-argument `RaycastWorld`, the script's entry
    /// (`JoltScene.cs` 2274–2281), charged to `RayCastBudget.Script`.
    WorldScriptRay {
        origin: [f32; 3],
        direction: [f32; 3],
        length: f32,
        count: u32,
        reply: Sender<Result<crate::ray_casts::ScriptRayCast, Refusal>>,
    },
    /// The five-argument `RaycastWorld`, the filtered entry
    /// (`JoltScene.cs` 2283–2284), charged through `BudgetFor`.
    WorldFilteredRay {
        origin: [f32; 3],
        direction: [f32; 3],
        length: f32,
        count: u32,
        flags: u32,
        reply: Sender<Result<crate::ray_casts::WorldCast, Refusal>>,
    },
    /// `RaycastActor` (`JoltScene.cs` 2293–2337): a ray against one part only.
    ActorRay {
        local: u32,
        origin: [f32; 3],
        direction: [f32; 3],
        length: f32,
        count: u32,
        flags: u32,
        reply: Sender<Result<crate::ray_casts::WorldCast, Refusal>>,
    },
    /// `SitAvatar` (`JoltScene.cs` 2345–2354): the untargeted sit ray against
    /// one part and the callback's answer (P3.25).
    SitRay {
        local: u32,
        camera: [f32; 3],
        offset: [f32; 3],
        av_offset: [f32; 3],
        reply: Sender<Result<crate::sit_ray::SitResponse, Refusal>>,
    },
    /// Both budgets' counters, as the capacity report reads them.
    RayBudgetReport {
        reply: Sender<Result<crate::ray_budget::RayBudgetReport, Refusal>>,
    },
    CreateBody {
        placed: Option<crate::body_flags::PlacedBody>,
        reply: Sender<Result<BodyReply, Refusal>>,
    },
    ReadPlaced {
        reply: Sender<Result<Vec<crate::body_flags::StepView>, Refusal>>,
    },
    PlacedGravity {
        index: usize,
        reply: Sender<Result<Option<f32>, Refusal>>,
    },
    /// The gravity factor a placed body carries, written as the pin's buoyancy or
    /// gravity modifier writes it (`JoltPrim.cs` 1813–1820, pushed at 891).
    PlacedGravitySet {
        index: usize,
        factor: f32,
        reply: Sender<Result<bool, Refusal>>,
    },
    /// A spin written on a placed body, marked as one a script wrote
    /// (`JoltPrim.cs` 1594–1604) so the rotation target gives it back at a
    /// let-go instead of ending it.
    PlacedAngular {
        index: usize,
        angular: [f32; 3],
        reply: Sender<Result<bool, Refusal>>,
    },
    ArmTarget {
        index: usize,
        settings: crate::target_body::TargetSettings,
        reply: Sender<Result<bool, Refusal>>,
    },
    CommandTarget {
        index: usize,
        command: crate::target_body::TargetCommand,
        reply: Sender<Result<bool, Refusal>>,
    },
    TargetFlags {
        index: usize,
        reply: Sender<Result<crate::target_body::TargetFlags, Refusal>>,
    },
    RemoveBody {
        reply: Sender<Result<BodyReply, Refusal>>,
    },
    Scene(Box<dyn FnOnce(&mut Engine) + Send>),
    Native {
        reply: Sender<Result<(), NativeError>>,
    },
    /// One closure on the physics thread. The drop scene uses it. The closure
    /// does not outlive the call.
    #[cfg(test)]
    Work {
        work: Box<dyn FnOnce() + Send>,
        done: Sender<()>,
    },
    /// Size, shape, rotation or a linked child, on the step owner.
    EditBody {
        index: usize,
        edit: BodyEdit,
        reply: Sender<Result<crate::body_flags::ResizeReply, Refusal>>,
    },
    /// Collision-shape count of one stored prim.
    ShapeCount {
        index: usize,
        reply: Sender<Result<Option<f32>, Refusal>>,
    },
}

/// A resize edit posted to the physics thread.
#[derive(Clone, Copy, Debug)]
pub enum BodyEdit {
    /// `JoltPrim.Size`. Full size, metres.
    Size([f32; 3]),
    /// `JoltPrim.Shape` for a uniform sphere at the current size.
    Sphere,
    /// Set the world position of a prim.
    Position([f32; 3]),
    /// Set the prim orientation, xyzw.
    Rotation([f32; 4]),
    /// Independent hold for a physical root.
    HoldStill(bool),
    /// `JoltPrim.IsPhysical` (`JoltPrim.cs` 1168–1221). The body is made again
    /// where the object is, carrying the velocity the actor has, and a series of
    /// plain sets survives it: the prim is kinematic again as soon as it is not
    /// physical (`JoltPrim.Kinematic.cs` 137–139, `JoltPrim.cs` 558).
    Physical(bool),
    /// One child of this root. The child has no body of its own.
    Link {
        /// World position, metres.
        position: [f32; 3],
        /// xyzw.
        rotation: [f32; 4],
        /// Full size, metres.
        size: [f32; 3],
    },
    /// Resize the `part`th child of this root.
    LinkedSize {
        /// Index among this root's children, in link order.
        part: usize,
        /// Full size, metres.
        size: [f32; 3],
    },
}

/// Test gate. The step signals `entered`, then waits until `release` or until
/// shutdown has sent `saw_stop` and received `proceed`.
struct Hold {
    entered: Sender<()>,
    release: Receiver<()>,
    saw_stop: Sender<()>,
    proceed: Receiver<()>,
}

#[cfg(test)]
struct Gates {
    entered: Receiver<()>,
    release: Sender<()>,
    saw_stop: Receiver<()>,
    proceed: Sender<()>,
}

#[cfg(test)]
fn hold_pair() -> (Hold, Gates) {
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let (saw_tx, saw_rx) = mpsc::channel();
    let (proceed_tx, proceed_rx) = mpsc::channel();
    (
        Hold {
            entered: entered_tx,
            release: release_rx,
            saw_stop: saw_tx,
            proceed: proceed_rx,
        },
        Gates {
            entered: entered_rx,
            release: release_tx,
            saw_stop: saw_rx,
            proceed: proceed_tx,
        },
    )
}

#[derive(Clone)]
struct Share {
    requests: SyncSender<Job>,
    /// One heartbeat waiting. The thread takes this before [`REQUEST_QUEUE`].
    heartbeats: SyncSender<Job>,
    /// Viewer camera rays. Not [`REQUEST_QUEUE`]. Depth [`CAMERA_RAY_BACKLOG`].
    camera: SyncSender<PendingRay>,
    camera_budget_ms: f64,
    wake: SyncSender<()>,
    stopping: Arc<AtomicBool>,
    heartbeat_seconds: f32,
    effective_rate: f32,
}

struct Engine {
    scene: Option<RegionScene>,
    /// The loaded `[Jolt] Gravity` and `MaxBodies` the scene is created with.
    /// `None` when the loaded gravity is not finite; the scene is then refused.
    scene_settings: Option<SceneSettings>,
    /// The loaded `[Jolt]` vehicle settings (`JoltScene.VehicleSettings`,
    /// `JoltScene.cs` 406) and `[Jolt] VehicleGroundGravityFactor`
    /// (`JoltScene.cs` 85), which the scene is created with before its first
    /// vehicle (Q161).
    vehicle_settings: crate::vehicle_laws::VehicleSettings,
    vehicle_ground_gravity: f32,
    collision_steps: i32,
    accumulator: Option<SubstepAccumulator>,
    total_steps: i64,
    last_count: i32,
    ready: bool,
    effective_rate: f32,
    heartbeat_seconds: f32,
    stopping: Arc<AtomicBool>,
    camera_budget_ms: f64,
    /// `RayCastMaxHits`, `RayCastMaxTestedHits`, `RayCastSimulatorBudgetMs`
    /// and `RayCastBudgetMs` for the camera's, the arrival ray's and the two
    /// `RaycastWorld` entries' `CastAll`.
    ray_limits: CastLimits,
    /// The clock the ray-cast budgets read and charge on
    /// (`PhysicsBackendSettings.RayCastClock`, `JoltScene.cs` 2367–2370). The
    /// wall clock in production; a test drives its own so what the budgets admit,
    /// refuse and charge does not depend on the machine's load.
    clock: Arc<dyn crate::ray_budget::RayClock>,
    /// Both budgets' spent time and counters for this heartbeat
    /// (`JoltPhysicsBackend.RayCasts.cs` 183–187). `BeginRayCastBudget` starts
    /// them again at the top of every simulate (`JoltScene.cs` 2794).
    budgets: crate::ray_budget::RayBudgets,
    /// `JoltScene.TimeDilation`. Starts at 1. The first heartbeat does not
    /// sample, matching `NoteHeartbeatGap` when no earlier simulate exists.
    dilation: DilationWindow,
    last_simulate: Option<Instant>,
    owner: crate::body_flags::StepOwner,
    /// The drop scenario. Ordinary regions leave this false.
    stock: bool,
    /// Index of the drop box in the step owner. Cleared when that body is removed.
    stock_index: Option<usize>,
    /// Pose read after the latest backend step. Samples return this value.
    /// Cleared with the body, so a later occupant of the same index is not the box.
    stock_cache: Option<StockBox>,
    /// The drop box was placed and then removed. Later heartbeats do not place another.
    stock_gone: bool,
}

/// The data `PhysicsActor.SetInertiaData` receives: the counterpart of
/// `PhysicsInertiaData` (`PhysicsInertia.cs`) — the linkset's total mass, its
/// centre of mass relative to the root part, the diagonal moments of inertia
/// relative to the centre of mass and the principal axes, and the principal
/// axis rotation (or the upper triangle of the inertia tensor).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InertiaData {
    /// `TotalMass`.
    pub mass: f32,
    /// `CenterOfMass`, relative to the root part.
    pub center: [f32; 3],
    /// `Inertia`: Ixx, Iyy and Izz.
    pub inertia: [f32; 3],
    /// `InertiaRotation`: the principal axis rotation, XYZW.
    pub rotation: [f32; 4],
}

/// One region's physics thread.
///
/// Drop sets shutdown and detaches the thread. It does not join.
pub struct Physics {
    share: Share,
    thread: Option<JoinHandle<()>>,
}

impl Physics {
    /// Starts the thread for the frame. The ini is `[Startup] physics = Jolt`
    /// and the heartbeat is the frame's own period, not a `FrameTime` key.
    /// An ordinary region does not place the stock drop box.
    pub fn for_frame(heartbeat_seconds: f32) -> Result<Self, SpawnError> {
        let config = Config::parse("[Startup]\nphysics = Jolt\n").map_err(|_| SpawnError)?;
        Self::start(&config, heartbeat_seconds)
    }

    /// The drop scenario. `[Jolt] PhysicsStepRate` is 0, so each heartbeat is
    /// one backend step of `heartbeat_seconds`. The 1 m box is placed on the
    /// worker before that step. [`Self::for_frame`] does not call this.
    pub fn for_stock_drop(heartbeat_seconds: f32) -> Result<Self, SpawnError> {
        let config = Config::parse("[Startup]\nphysics = Jolt\n[Jolt]\nPhysicsStepRate = 0\n")
            .map_err(|_| SpawnError)?;
        Self::open(&config, heartbeat_seconds, true)
    }

    /// Starts the thread. `heartbeat_seconds` is passed to [`jolt_config::load`]
    /// and is not read from `[Startup] FrameTime`. The stock drop box is not
    /// placed.
    pub fn start(config: &Config, heartbeat_seconds: f32) -> Result<Self, SpawnError> {
        Self::open(config, heartbeat_seconds, false)
    }

    /// [`Self::start`] for the drop scenario on a caller-supplied ini.
    #[cfg(test)]
    fn start_stock(config: &Config, heartbeat_seconds: f32) -> Result<Self, SpawnError> {
        Self::open(config, heartbeat_seconds, true)
    }

    /// [`Self::start`] with a camera budget that never runs out: the limit
    /// is `i64::MAX` stopwatch ticks, so every queued camera ray is answered
    /// on the next heartbeat whatever the machine's load. A replay that
    /// queues several rays against moving bodies needs them all cast on the
    /// heartbeat the recording cast them on.
    #[cfg(test)]
    pub(crate) fn start_unbudgeted(
        config: &Config,
        heartbeat_seconds: f32,
    ) -> Result<Self, SpawnError> {
        let mut loaded = jolt_config::load(config, heartbeat_seconds);
        loaded.config.camera_ray_budget_ms = f32::MAX;
        Self::open_loaded(loaded, false, None)
    }

    fn open(config: &Config, heartbeat_seconds: f32, stock: bool) -> Result<Self, SpawnError> {
        Self::open_loaded(jolt_config::load(config, heartbeat_seconds), stock, None)
    }

    /// [`Self::start`] with the clock the ray-cast budgets read and charge on
    /// (`PhysicsBackendSettings.RayCastClock`, forwarded at `JoltScene.cs` 475 and
    /// set by the module at 2367–2370). [`SystemClock`] is the production clock;
    /// a test drives its own, so what the budgets admit, refuse and charge does
    /// not depend on the machine's load.
    pub fn start_with_clock(
        config: &Config,
        heartbeat_seconds: f32,
        clock: Arc<dyn crate::ray_budget::RayClock>,
    ) -> Result<Self, SpawnError> {
        Self::open_loaded(
            jolt_config::load(config, heartbeat_seconds),
            false,
            Some(clock),
        )
    }

    fn open_loaded(
        loaded: jolt_config::JoltLoad,
        stock: bool,
        clock: Option<Arc<dyn crate::ray_budget::RayClock>>,
    ) -> Result<Self, SpawnError> {
        let (requests_tx, requests_rx) = mpsc::sync_channel(REQUEST_QUEUE);
        let (heartbeats_tx, heartbeats_rx) = mpsc::sync_channel(1);
        let (camera_tx, camera_rx) = mpsc::sync_channel(CAMERA_RAY_BACKLOG);
        let (wake_tx, wake_rx) = mpsc::sync_channel(1);
        let stopping = Arc::new(AtomicBool::new(false));
        let share = Share {
            requests: requests_tx,
            heartbeats: heartbeats_tx,
            camera: camera_tx,
            camera_budget_ms: f64::from(loaded.config.camera_ray_budget_ms),
            wake: wake_tx,
            stopping: Arc::clone(&stopping),
            heartbeat_seconds: loaded.heartbeat_seconds,
            effective_rate: loaded.effective_step_rate,
        };

        let thread = std::thread::Builder::new()
            .name("ferroan-physics".to_owned())
            .spawn(move || {
                run(
                    Engine::from_load(&loaded, stopping, stock, clock),
                    heartbeats_rx,
                    requests_rx,
                    camera_rx,
                    wake_rx,
                )
            })
            .map_err(|_| SpawnError)?;
        Ok(Self {
            share,
            thread: Some(thread),
        })
    }

    /// The heartbeat passed to [`jolt_config::load`].
    pub fn heartbeat_seconds(&self) -> f32 {
        self.share.heartbeat_seconds
    }

    /// [`JoltLoad::effective_step_rate`] for that heartbeat.
    pub fn effective_rate(&self) -> f32 {
        self.share.effective_rate
    }

    /// What the frame does on one tick: post the heartbeat on the path the
    /// thread serves first, and take the pose from that reply. The heartbeat
    /// does not use [`REQUEST_QUEUE`]. The sample is not sent first.
    pub fn frame_tick(&self, frame_seconds: f64) -> Result<Pose, Refusal> {
        self.frame_tick_held(frame_seconds, Vec::new())
            .map_err(|(refusal, _held)| refusal)
    }

    /// [`Self::frame_tick`] that drains `held` before the step.
    ///
    /// A post that does not reach the worker returns `held` so the caller
    /// can keep it. Once the worker has taken the heartbeat, the ray and
    /// body replies belong to that simulate.
    pub fn frame_tick_held(
        &self,
        frame_seconds: f64,
        held: Vec<HeldWork>,
    ) -> Result<Pose, (Refusal, Vec<HeldWork>)> {
        let step = self.share.heartbeat_held(frame_seconds, None, held)?;
        Ok(Pose {
            ready: true,
            last_count: step.count,
            total_steps: step.total_steps,
            time_dilation_bits: step.time_dilation_bits,
            stock_box: step.stock_box,
        })
    }

    /// Post one heartbeat and wait for its step count.
    pub fn heartbeat(&self, frame_seconds: f64) -> Result<Step, Refusal> {
        self.share.heartbeat(frame_seconds, None)
    }

    /// Queue one viewer camera ray. The next heartbeat casts it against the
    /// region scene with the AllPrims filter. A full channel answers a miss at once.
    pub fn camera_ray(&self, ray: CameraRay) -> Receiver<CameraReply> {
        self.share.camera_ray(ray)
    }

    /// `SupportsRayCast`: `[Jolt] CameraRayBudgetMs > 0` (`JoltScene.cs` 2679).
    #[must_use]
    pub fn supports_camera_ray(&self) -> bool {
        crate::camera_ray::supports_ray(self.share.camera_budget_ms)
    }

    /// Read the post-step pose.
    ///
    /// A sample posted while a step is running waits until that step finishes,
    /// as `TryGetBodyState` does under `_simLock`. Cached pose reads, the
    /// `JoltPrim.Position` equivalent, must not call this.
    pub fn sample(&self) -> Result<Pose, Refusal> {
        self.share.sample()
    }

    /// A script ray. The `llCastRay` cast is a later row, so this misses.
    pub fn script_ray(&self) -> Result<RayReply, Refusal> {
        self.share.script_ray()
    }

    /// The arrival landing ray (P3.16): `ScenePresence.MakeRootAgent`'s
    /// `RayCastFiltered` (`Scene.cs` 2488–2493) through
    /// `JoltScene.RaycastWorld`'s five-argument entry (`JoltScene.cs`
    /// 2283–2284) and `CastAll` (2415–2448). The direction is the fixed
    /// `(0, 0, -1)` `MakeRootAgent` casts, the filter is
    /// `ToQueryFilter(BackFaceCull | PrimsNonPhantomAgents)`, and `count` is
    /// what the caller passes (`PHYS_NUMBER_COLLISIONS` in production),
    /// clamped to `[Jolt] RayCastMaxHits`.
    ///
    /// The request goes on the P3.3 queue and is answered on the physics
    /// thread, as the C# cast takes `_simLock`. A cast the simulator's ray
    /// budget refuses or cuts short, and a worker with no region scene,
    /// answer no hits, as the five-argument entry gives those callers no
    /// hits. [`crate::arrival_landing`] turns the hits into a landing height.
    pub fn arrival_ray(
        &self,
        origin: [f32; 3],
        length: f32,
        count: u32,
    ) -> Result<Vec<crate::LandingHit>, Refusal> {
        self.share.arrival_ray(origin, length, count)
    }

    /// The rez placement ray (P3.16b): `Scene.GetNewRezLocation`'s
    /// `RayCastFiltered` (`Scene.cs` 2488–2493) through
    /// `JoltScene.RaycastWorld`'s five-argument entry (`JoltScene.cs`
    /// 2283–2284) and `CastAll` (2415–2448). The caller supplies the start,
    /// the unit direction and the length `GetNewRezLocation` computes
    /// (`Scene.cs` 2528–2533, one metre past the segment), `count` is its
    /// `physcount` (`REZ_HIT_COUNT` in production), clamped to
    /// `[Jolt] RayCastMaxHits`, and the filter is
    /// `ToQueryFilter(BackFaceCull | land | physical | nonphysical
    /// | LSLPhantom)` (`REZ_FILTER_BITS`), which includes the terrain layer.
    ///
    /// The request goes on the P3.3 queue and is answered on the physics
    /// thread, as the C# cast takes `_simLock`. A cast the simulator's ray
    /// budget refuses or cuts short, and a worker with no region scene, both
    /// answer no hits, as the five-argument entry gives those callers no
    /// hits. What the hits become is the caller's: the selection
    /// `GetNewRezLocation` does with them is `rez_placement` in this crate,
    /// and the terrain rule a miss keeps is P2.8a's `rez_position` in
    /// `ferroan-scene`.
    pub fn rez_ray(
        &self,
        origin: [f32; 3],
        direction: [f32; 3],
        length: f32,
        count: u32,
    ) -> Result<Vec<crate::RezHit>, Refusal> {
        self.share.rez_ray(origin, direction, length, count)
    }

    /// The four-argument `RaycastWorld` (P3.17b): the script's `llCastRay` entry,
    /// charged to `[Jolt] RayCastBudgetMs`. A cast the region had no time left
    /// for, or that ran out of it, answers
    /// [`ScriptRayCast::exceeded`](crate::ray_casts::ScriptRayCast) instead of
    /// hits, as the C# entry throws `RayCastTimeExceededException` and the script
    /// engine reports Second Life's `RCERR_CAST_TIME_EXCEEDED`
    /// (`JoltScene.cs` 2262–2264 and 2274–2281).
    pub fn raycast_world_script(
        &self,
        origin: [f32; 3],
        direction: [f32; 3],
        length: f32,
        count: u32,
    ) -> Result<crate::ray_casts::ScriptRayCast, Refusal> {
        self.share
            .world_script_ray(origin, direction, length, count)
    }

    /// The five-argument `RaycastWorld` (P3.17b): the filtered entry the
    /// simulator's rez placement, its landing ray and OpenSim's `llCastRay` use.
    /// It is charged through `BudgetFor`, so today every such cast goes to
    /// `[Jolt] RayCastSimulatorBudgetMs`, and a refused or cut-short cast answers
    /// no hits (`JoltScene.cs` 2266–2271 and 2283–2284).
    pub fn raycast_world_filtered(
        &self,
        origin: [f32; 3],
        direction: [f32; 3],
        length: f32,
        count: u32,
        flags: u32,
    ) -> Result<crate::ray_casts::WorldCast, Refusal> {
        self.share
            .world_filtered_ray(origin, direction, length, count, flags)
    }

    /// `RaycastActor` (P3.17b): a ray against one part only, as ubODE's is. The
    /// part's kind must be in `flags`, back faces count unless
    /// `FILTER_BACK_FACE_CULL` is set, and the depth is from the caller's start
    /// (`JoltScene.cs` 2286–2337). A part welded into its linkset is answered on
    /// its root's compound and keeps the hits on its own sub-shape alone, and
    /// the root on sub-shape 0 alone (P3.25; the recording is
    /// `fixtures/jolt-record/sit-ray.txt`).
    pub fn raycast_actor(
        &self,
        local: u32,
        origin: [f32; 3],
        direction: [f32; 3],
        length: f32,
        count: u32,
        flags: u32,
    ) -> Result<crate::ray_casts::WorldCast, Refusal> {
        self.share
            .actor_ray(local, origin, direction, length, count, flags)
    }

    /// `SitAvatar` (P3.25): where an avatar sits on a part with no sit target —
    /// the untargeted actor ray and the callback's statuses, run through the
    /// queue as the pin runs it off the caller's thread
    /// (`JoltScene.cs` 2345–2354, `JoltSitAvatar.cs` 68–348). `local` is the
    /// part's local id and 0 for no actor; `camera` the avatar's camera
    /// position; `offset` the clicked point relative to the part's position;
    /// `av_offset` the avatar's sit offset, core's `(0.35, 0, 0.65)`
    /// (`ScenePresence.cs` 3695 at Pin10). The answer is what
    /// `PhysicsSitResponse` receives: the status, the part's id, and the seat
    /// offset and orientation relative to the part. The `[Jolt] PhysicsSit`
    /// gate and core's own seating are the sit rows' (P3.78, P3.79).
    pub fn sit_ray(
        &self,
        local: u32,
        camera: [f32; 3],
        offset: [f32; 3],
        av_offset: [f32; 3],
    ) -> Result<crate::sit_ray::SitResponse, Refusal> {
        self.share.sit_ray(local, camera, offset, av_offset)
    }

    /// Both ray-cast budgets' counters, as `GetCapacityStats`' ray fields answer
    /// them: the casts made, refused and cut short on each, their time, and the
    /// most one heartbeat spent on both together.
    pub fn ray_budget_report(&self) -> Result<crate::ray_budget::RayBudgetReport, Refusal> {
        self.share.ray_budget_report()
    }

    /// Body create with no descriptor. Nothing is stored.
    pub fn create_body(&self) -> Result<BodyReply, Refusal> {
        self.share.body(true)
    }

    /// Store one placed body on the step owner. The next heartbeat steps it.
    pub fn create_placed(
        &self,
        placed: crate::body_flags::PlacedBody,
    ) -> Result<BodyReply, Refusal> {
        self.share.create_placed(placed)
    }

    /// Views of the bodies [`Self::create_placed`] stored, in insert order.
    pub fn placed_views(&self) -> Result<Vec<crate::body_flags::StepView>, Refusal> {
        self.share.placed_views()
    }

    /// Gravity factor of one stored body.
    pub fn placed_gravity(&self, index: usize) -> Result<Option<f32>, Refusal> {
        self.share
            .call(move |reply| Job::PlacedGravity { index, reply })
    }

    /// Write the gravity factor one stored body carries, as the pin writes it from
    /// buoyancy and the gravity modifier (`JoltPrim.cs` 891, 1813–1820). A missing
    /// body returns false; a factor that is not finite also reports
    /// `physics.prim-finite` and writes nothing.
    pub fn set_placed_gravity(&self, index: usize, factor: f32) -> Result<bool, Refusal> {
        if !factor.is_finite() {
            // One script-settable float, guarded by the pin at `JoltPrim.cs` 1441.
            // The refusal reports `physics.prim-finite` as the row names
            // (`docs/LIMITS.md`), on the script route this value arrives on.
            crate::target_body::report_refused(1, 1);
            return Ok(false);
        }
        self.share.call(move |reply| Job::PlacedGravitySet {
            index,
            factor,
            reply,
        })
    }

    /// Write a spin on one stored body the way a script's `RotationalVelocity`
    /// does (`JoltPrim.cs` 1594–1604): the rotation target takes such a spin as
    /// the speed it starts from, and gives it back when it is let go. A missing
    /// body returns false; a component that is not finite also reports
    /// `physics.prim-finite` and writes nothing.
    pub fn set_placed_angular(&self, index: usize, angular: [f32; 3]) -> Result<bool, Refusal> {
        let failed = crate::native::unusable_floats(&angular, false);
        if failed > 0 {
            // Three floats, guarded by the pin at `JoltPrim.cs` 1599.
            crate::target_body::report_refused(3, failed);
            return Ok(false);
        }
        self.share.call(move |reply| Job::PlacedAngular {
            index,
            angular,
            reply,
        })
    }

    /// Attach the move, hover and grab controller to one stored body.
    ///
    /// A missing body or non-finite setting returns false. A refused request
    /// leaves any existing controller attached.
    pub fn arm_target(
        &self,
        index: usize,
        settings: crate::target_body::TargetSettings,
    ) -> Result<bool, Refusal> {
        self.share.call(move |reply| Job::ArmTarget {
            index,
            settings,
            reply,
        })
    }

    /// Store one script request on the controller for `index`.
    ///
    /// False means that body has no controller, or the request was not finite.
    /// A spin grab also writes that angular velocity on the same body.
    pub fn command_target(
        &self,
        index: usize,
        command: crate::target_body::TargetCommand,
    ) -> Result<bool, Refusal> {
        self.share.call(move |reply| Job::CommandTarget {
            index,
            command,
            reply,
        })
    }

    /// The controller's plan for `index` after the last heartbeat.
    pub fn target_flags(&self, index: usize) -> Result<crate::target_body::TargetFlags, Refusal> {
        self.share
            .call(move |reply| Job::TargetFlags { index, reply })
    }

    /// Runs a size, shape or link edit on the physics thread.
    pub fn edit_body(
        &self,
        index: usize,
        edit: BodyEdit,
    ) -> Result<crate::body_flags::ResizeReply, Refusal> {
        self.share.edit_body(index, edit)
    }

    /// Shapes a stored prim adds. A box or a sphere is 1.
    pub fn shape_count(&self, index: usize) -> Result<Option<f32>, Refusal> {
        self.share.shape_count(index)
    }

    /// Drop the most recently stored body and free its slot.
    pub fn remove_body(&self) -> Result<BodyReply, Refusal> {
        self.share.body(false)
    }

    /// Install the row-major terrain samples for one 256 m region on the owner
    /// thread. A second call swaps the held field live: the previous terrain body
    /// is removed and its shape handle released once the new body holds the new
    /// shape, as Pin9's `SetTerrain` does when the terrain module re-fires on a
    /// tainted edit (`JoltScene.cs` 3552-3615).
    pub fn set_scene_terrain(&self, heights: &[f32]) -> Result<(), NativeError> {
        let cells = crate::native::REGION_METRES.pow(2);
        if heights.len() != cells {
            ferroan_diag::refuse(
                ferroan_diag::PHYSICS_SCENE_HEIGHTS,
                Kind::Hard,
                cells as u64,
                heights.len() as u64,
                "physics.scene",
            );
            return Err(NativeError::Bounds);
        }
        if !heights.iter().all(|height| height.is_finite()) {
            return Err(NativeError::Bounds);
        }
        let heights = heights.to_vec();
        self.with_scene(move |scene| scene.set_height_map(&heights))
    }

    /// The region water plane in metres for the same scene, as `SetWaterLevel`
    /// (`JoltScene.cs` 3691-3695) pushes it to the backend's `SetWaterHeight`
    /// (`JoltPhysicsBackend.cs` 4604-4609). A non-finite height is refused and
    /// the stored height stays.
    pub fn set_scene_water(&self, height: f32) -> Result<(), NativeError> {
        self.with_scene(move |scene| scene.set_water_height(height))
    }

    /// The water plane height in metres the worker's scene stores: the backend's
    /// `_waterHeight`, kept for buoyancy and queries.
    pub fn scene_water_height(&self) -> Result<f32, NativeError> {
        self.with_scene(|scene| Ok(scene.water_height()))
    }

    /// The bilinear terrain height at region XY from the field the worker's
    /// scene retained when it cooked the heightfield, as `TerrainHeightAt`
    /// (`JoltScene.cs` 195-210) reads it. A scene with no field reads 0.
    pub fn scene_terrain_height_at(&self, x: f32, y: f32) -> Result<f32, NativeError> {
        self.with_scene(move |scene| Ok(scene.terrain_height_at(x, y)))
    }

    /// `JoltPrim.VehicleType` (`JoltPrim.cs` 2303-2332): the script's vehicle
    /// type on a placed prim. A type that leaves the controller active registers
    /// the prim with the per-frame drive and builds its controller; one that
    /// leaves it inactive unwinds the registration and destroys the controller
    /// with it (2324-2331), as the C# does. `false` for a local the scene does
    /// not hold as a placed prim.
    pub fn scene_vehicle_type(&self, local: u32, code: i32) -> Result<bool, NativeError> {
        self.with_scene(move |scene| Ok(scene.set_prim_vehicle_type(local, code)))
    }

    /// `JoltPrim.VehicleFloatParam` (2335-2340): a script's float vehicle
    /// setting. A non-finite value is ignored and the stored one stays, as the
    /// C# ignores it (`VehicleController.process_float_param`). The body wakes,
    /// so a sleeping controller steps with it (2740-2744).
    pub fn scene_vehicle_float(
        &self,
        local: u32,
        code: i32,
        value: f32,
    ) -> Result<bool, NativeError> {
        self.with_scene(move |scene| Ok(scene.set_prim_vehicle_float(local, code, value)))
    }

    /// `JoltPrim.VehicleVectorParam` (2342-2347): a script's vector vehicle
    /// setting, which is how a motor direction is set. A non-finite component is
    /// ignored and the stored one stays.
    pub fn scene_vehicle_vector(
        &self,
        local: u32,
        code: i32,
        value: [f32; 3],
    ) -> Result<bool, NativeError> {
        self.with_scene(move |scene| Ok(scene.set_prim_vehicle_vector(local, code, value)))
    }

    /// `JoltPrim.VehicleRotationParam` (2349-2354): a script's rotation vehicle
    /// setting, the motor's reference frame.
    pub fn scene_vehicle_rotation(
        &self,
        local: u32,
        code: i32,
        value: [f32; 4],
    ) -> Result<bool, NativeError> {
        self.with_scene(move |scene| Ok(scene.set_prim_vehicle_rotation(local, code, value)))
    }

    /// `JoltPrim.VehicleFlags` (2356-2361): `llSetVehicleFlags`, with `remove`
    /// telling the set and the remove apart.
    pub fn scene_vehicle_flags(
        &self,
        local: u32,
        script: i32,
        remove: bool,
    ) -> Result<bool, NativeError> {
        self.with_scene(move |scene| Ok(scene.set_prim_vehicle_flags(local, script, remove)))
    }

    /// A mouse drag of a vehicle (core's `SteerGrab`, `JoltPrim.Grabbed`
    /// 1833-1843). Under InWorldz the drag's target runs in place of the
    /// controller, so nothing steps while the drag is on (2586); under Second
    /// Life it does not suppress it. A prim that is not a vehicle keeps nothing.
    pub fn scene_vehicle_grabbed(&self, local: u32, grabbed: bool) -> Result<(), NativeError> {
        self.with_scene(move |scene| {
            scene.set_vehicle_grabbed(local, grabbed);
            Ok(())
        })
    }

    /// Whether a prim is kept still, for a build-tool selection or a hold for
    /// riders (`JoltPrim.Selected`, 1874-1881). A vehicle kept still does not
    /// step at all (2581).
    pub fn scene_vehicle_selected(&self, local: u32, selected: bool) -> Result<(), NativeError> {
        self.with_scene(move |scene| {
            scene.set_vehicle_selected(local, selected);
            Ok(())
        })
    }

    /// `JoltScene.VehicleClock`'s reading for this scene's controllers, in ticks
    /// (1e7 to the second): what a controller's motor reset clock reads
    /// (`vehicle_step.rs`'s `VehicleController::check_reset_motors`, which
    /// releases the motors after a gap of over a second, `VehicleController.cs`
    /// 1644). The harness sets it before every heartbeat
    /// (`Harness.cs` 1872, 1913-1917) so it can step faster than real time. A
    /// region leaves the pin's field null and the pin's controllers read the
    /// wall clock (`JoltScene.cs` 165-167, 186); nothing in a Ferroan region
    /// calls this yet — the frame loop is the production feed once it is wired
    /// — so until then a region's controllers read this stored clock, frozen
    /// where the scene started it, and not the wall clock the pin's would read:
    /// the behaviour gap `docs/found/Q161.md` records, with the probe that
    /// proved it. A controller made before the call reads what it holds.
    pub fn set_scene_vehicle_clock(&self, ticks: i64) -> Result<(), NativeError> {
        self.with_scene(move |scene| {
            scene.set_vehicle_ticks(ticks);
            Ok(())
        })
    }

    /// What one vehicle's last Update left: the drive's record and the state of
    /// its step force provider. `None` for a local the scene does not host as a
    /// vehicle. This is the subject of the `vehiclestatus` diagnostic
    /// (`JoltScene.VehicleStatus`, 854-866) and of the vehicle channel's tests.
    /// The read drains the provider's collision-step count.
    pub fn scene_vehicle_status(
        &self,
        local: u32,
    ) -> Result<Option<crate::VehicleStatus>, NativeError> {
        self.with_scene(move |scene| Ok(scene.vehicle_status(local)))
    }

    /// Test-only: the vehicle settings and the ground-gravity fudge this
    /// worker's region scene carries, the two `JoltScene.Initialise` reads off
    /// the region (`JoltScene.cs` 406). They come from the loaded `[Jolt]`
    /// section through [`Engine::from_load`], and the scene is made lazily by
    /// [`Self::with_scene`], the only production caller of
    /// `RegionScene::with_vehicle_settings`. Making the scene is part of the
    /// read, as every other scene call does it.
    #[cfg(test)]
    pub fn scene_vehicle_settings(
        &self,
    ) -> Result<(crate::vehicle_laws::VehicleSettings, f32), NativeError> {
        self.with_scene(|scene| Ok(scene.vehicle_settings()))
    }

    /// Add a wood box to the same native scene that the frame heartbeat advances.
    pub fn add_scene_box(
        &self,
        half: [f32; 3],
        position: [f32; 3],
        dynamic: bool,
        gravity_factor: f32,
    ) -> Result<usize, NativeError> {
        self.with_scene(move |scene| scene.add_wood_box(half, position, dynamic, gravity_factor))
    }

    /// Add a character controller (an avatar) to the same native scene, and
    /// return its handle. `CreateCharacter`
    /// (`JoltPhysicsBackend.cs` 3024); a non-finite position or an unusable
    /// orientation is refused. A character past 256 live characters is
    /// refused before any allocation and reported as
    /// `physics.scene-characters`; removal frees the slot.
    pub fn add_scene_character(&self, desc: crate::MarkerDesc) -> Result<u32, NativeError> {
        self.with_scene(move |scene| scene.add_character(&desc))
    }

    /// `SetCharacterMovement` (3954): the intent the character's next step
    /// reads. C# drops a non-finite desired velocity; the thread API refuses
    /// it.
    pub fn set_scene_character_movement(
        &self,
        handle: u32,
        desired: [f32; 3],
        jump: bool,
        flying: bool,
    ) -> Result<(), NativeError> {
        self.with_scene(move |scene| scene.set_character_movement(handle, desired, jump, flying))
    }

    /// `SetCharacterBuoyancy` (4428): the attachment's buoyancy on the
    /// wearer, which `StepCharacter` scales gravity by
    /// (`Gravity.Z * (1 - buoyancy)`, 4118). C# counts a non-finite value and
    /// leaves the stored one; the thread API refuses it and leaves the scene
    /// unchanged.
    pub fn set_scene_character_buoyancy(
        &self,
        handle: u32,
        buoyancy: f32,
    ) -> Result<(), NativeError> {
        self.with_scene(move |scene| scene.set_character_buoyancy(handle, buoyancy))
    }

    /// `SetCharacterMass` (`JoltPhysicsBackend.cs` 3904-3912): the record's
    /// own mass, which `StepCharacter` hands the controller at its next step
    /// (4260-4262) and which a strike meets an object with. C# counts a
    /// non-finite or a non-positive mass and leaves the stored one; the thread
    /// API refuses it and leaves the scene unchanged. A handle the scene does
    /// not hold answers `Body`.
    pub fn set_scene_character_mass(&self, handle: u32, mass: f32) -> Result<(), NativeError> {
        self.with_scene(move |scene| scene.set_character_mass(handle, mass))
    }

    /// `SetCharacterShape` (`JoltPhysicsBackend.cs` 3867-3902): the avatar's
    /// new capsule, on its live controller and on its query marker. The
    /// controller's swap runs at the pin's `float.MaxValue` penetration depth,
    /// so it touches no allocator; the old shape pair leaves, the marker keeps
    /// its body id and takes the new shape, and a radius that moved rebuilds
    /// the controller over the new supporting plane (3893-3894). C# counts a
    /// non-finite half-height or radius and leaves the character alone; the
    /// thread API refuses it and leaves the scene unchanged. A refused swap
    /// answers `Ok` as the pin's `void` does, keeping the old shape.
    pub fn set_scene_character_shape(
        &self,
        handle: u32,
        half_height: f32,
        radius: f32,
    ) -> Result<(), NativeError> {
        self.with_scene(move |scene| scene.set_character_shape(handle, half_height, radius))
    }

    /// `SetCharacterTransform` (`JoltPhysicsBackend.cs` 3795-3807): the
    /// position set, which the actor's `Position` setter
    /// (`JoltCharacter.cs` 281-293 — the teleport or direct set ScenePresence
    /// writes) forwards while the character is valid. The controller takes the
    /// position and the rotation and is marked `Placed`, so the next step
    /// reads the placed set-out; the velocity is carried, not cleared — the
    /// un-bury that clears it is [`Self::reground_scene_character`]. C# counts
    /// a non-finite position or an unusable orientation and leaves the
    /// character alone; the thread API refuses it and leaves the scene
    /// unchanged. A handle the scene does not hold answers `Body`.
    pub fn set_scene_character_transform(
        &self,
        handle: u32,
        position: [f32; 3],
        orientation: [f32; 4],
    ) -> Result<(), NativeError> {
        self.with_scene(move |scene| scene.set_character_transform(handle, position, orientation))
    }

    /// `ReGroundCharacter` (`JoltPhysicsBackend.cs` 3819-3839): snap the
    /// capsule to `position` and clear what the step carries — the
    /// controller's velocity and the record's moved velocity — so a
    /// just-lifted avatar does not bring its accumulated fall speed into the
    /// next step. The actor's `ReGround` law (`character.rs`) zeroes its own
    /// two velocity fields and forwards here while the character is valid;
    /// the scene's post-terrain-edit pass reaches the same call. C# counts a
    /// non-finite position and leaves the character alone; the thread API
    /// refuses it and leaves the scene unchanged. A handle the scene does not
    /// hold answers `Body`.
    pub fn reground_scene_character(
        &self,
        handle: u32,
        position: [f32; 3],
    ) -> Result<(), NativeError> {
        self.with_scene(move |scene| scene.re_ground_character(handle, position))
    }

    /// The drain's character readout (`BuildCharacterState`, 4079) in step
    /// order after any preceding heartbeat.
    pub fn scene_character_states(&self) -> Result<Vec<crate::SceneCharacterState>, NativeError> {
        self.with_scene(|scene| scene.character_states())
    }

    /// Test read-out: the record's and the controller's shape state for one
    /// character (3867-3912), or `None` when the scene holds no such
    /// character. Q151's size recording reflects the same fields off the pin's
    /// record and controller (`avatar-size.txt`), so its `before_*` and
    /// `after_*` lines compare against what the port carries instead of
    /// against a second derivation of the two methods inside the test. The
    /// read-out is destructured into a plain tuple — capsule half-height,
    /// capsule radius, supporting radius, the record's mass, the controller's
    /// mass, the stand half, the marker's body id, the marker's handle, the
    /// user data, the controller's id and the supporting plane's distance —
    /// the same way as the step-up gate's, so the native module's test type
    /// never leaves it.
    #[cfg(test)]
    pub fn scene_character_shape(&self, handle: u32) -> Result<Option<SizeReadout>, NativeError> {
        self.with_scene(move |scene| {
            Ok(scene.read_character_shape(handle).map(|read| {
                (
                    read.capsule_half_height,
                    read.capsule_radius,
                    read.support_radius,
                    read.mass,
                    read.controller_mass,
                    read.stand_half,
                    read.marker_body,
                    read.marker_handle,
                    read.user_data,
                    read.controller_id,
                    read.support_plane_distance,
                )
            }))
        })
    }

    /// Test read-out: the controller's pose for one character — position,
    /// rotation, its own linear velocity and its raw ground body id — or
    /// `None` when the scene holds no such character. Q150's position
    /// recording reflects the same fields off the pin's controller
    /// (`avatar-position.txt`), so its transform writes, the velocity a set
    /// carries and a reground clears, and its ground comparisons read back
    /// through this instead of through a second derivation of 3795-3807 and
    /// 3819-3839 inside the test. Destructured into a plain tuple the way the
    /// size and gate read-outs are, so the native module's test type never
    /// leaves it.
    #[cfg(test)]
    pub fn scene_character_pose(&self, handle: u32) -> Result<Option<PoseReadout>, NativeError> {
        self.with_scene(move |scene| {
            Ok(scene.read_character_pose(handle).map(|read| {
                (
                    read.position,
                    read.rotation,
                    read.linear_velocity,
                    read.ground,
                )
            }))
        })
    }

    /// Test read-out: the `ExtendedUpdateSettings` the last step handed
    /// `CharacterVirtual.ExtendedUpdate` for this character (4250-4264), or
    /// `None` before its first step. The pin stores no copy of them, so the
    /// avatar recordings compare their `ext_*` fields against this read-out
    /// instead of against a second derivation of 4249 inside the test.
    #[cfg(test)]
    pub fn scene_character_extended_update(
        &self,
        handle: u32,
    ) -> Result<Option<oxijolt_sys::JPH_ExtendedUpdateSettings>, NativeError> {
        self.with_scene(move |scene| Ok(scene.read_character_extended_update(handle)))
    }

    /// Test read-out: the movement intent the record holds (5550-5554) and the
    /// jump and flying flags `SetCharacterMovement` (3954-3966) writes with it,
    /// or `None` when the scene holds no such character. Q574's guard recording
    /// compares the pin's stored fields against this read-out.
    #[cfg(test)]
    pub fn scene_character_desired(
        &self,
        handle: u32,
    ) -> Result<Option<([f32; 3], bool, bool)>, NativeError> {
        self.with_scene(move |scene| Ok(scene.read_character_desired(handle)))
    }

    /// Test read-out: the controller's mass, the record's own `Mass` and its
    /// `Flying` flag for one character (4260-4262), or `None` when the scene
    /// holds no such character. The pin's mass probe reflects the same three
    /// (`avatar-mass.txt`), so the recording's mass lines compare against
    /// what the port carries instead of against a second derivation of 4260
    /// inside the test.
    #[cfg(test)]
    pub fn scene_character_mass(
        &self,
        handle: u32,
    ) -> Result<Option<(f32, f32, bool)>, NativeError> {
        self.with_scene(move |scene| Ok(scene.read_character_mass(handle)))
    }

    /// Test read-out: the step-up gate's verdict for one character at one
    /// explicit velocity and dt, without stepping (3255-3281, the call the
    /// step makes at 4246), or `None` when the scene holds no such character.
    /// The read-out is destructured into a plain tuple — verdict, character
    /// position, ground state, ground body id, supported flag — the same way
    /// as the two reads above, so the test type `GateReadout` never leaves
    /// the native module. Q148's loose-gate probe reflects the pin's own
    /// `LooseObjectInStep` (`avatar-loose-gate.txt`), so the recording's case
    /// lines compare against what the port's gate really computed instead of
    /// against a second derivation of 3255-3281 inside the test.
    #[cfg(test)]
    pub fn scene_character_step_up_gate(
        &self,
        handle: u32,
        velocity: [f32; 3],
        dt: f32,
    ) -> Result<Option<StepUpGateReadout>, NativeError> {
        self.with_scene(move |scene| {
            Ok(scene
                .read_character_step_up_gate(handle, velocity, dt)
                .map(|read| {
                    (
                        read.verdict,
                        read.position,
                        read.ground_state,
                        read.ground,
                        read.supported,
                    )
                }))
        })
    }

    /// `RemoveCharacter` (3760): the query marker, the controller and the
    /// two shapes leave the scene.
    pub fn remove_scene_character(&self, handle: u32) -> Result<(), NativeError> {
        self.with_scene(move |scene| scene.remove_character(handle))
    }

    /// Put the frame's restored prims in the region scene the camera ray
    /// casts against. Each local in `remove` leaves first. A local in `place`
    /// replaces its old body. Placement stops at the first prim past
    /// `physics.scene-bodies`. Returns how many of `place` are in the scene.
    pub fn sync_scene_prims(
        &self,
        remove: Vec<u32>,
        place: Vec<crate::ScenePrim>,
    ) -> Result<usize, NativeError> {
        self.with_scene(move |scene| Ok(scene.sync_prims(&remove, &place)))
    }

    /// Re-cook the prims the frame changed: `PhysicsActor.Size` and `Shape`
    /// (`JoltPrim.cs` 1141–1168). A part the scene holds keeps what holds it —
    /// a lone part's body and handle, a welded part's place in its root's
    /// compound — and takes the new shape, whose old contacts the engine drops
    /// with the swap. A part the scene does not hold is placed. Returns how
    /// many were applied.
    pub fn recook_scene_prims(&self, place: Vec<crate::ScenePrim>) -> Result<usize, NativeError> {
        self.with_scene(move |scene| Ok(scene.recook_prims(&place)))
    }

    /// Give placed prims a new friction and restitution in place, keeping
    /// each body's pose and velocity. Each entry is a part's local id, its
    /// friction and its restitution. Returns how many had a body. A batch
    /// past `physics.material-batch`, the scene's box slots, is refused
    /// before any setter runs — a non-physical part's entry runs the
    /// `WakeWhatRestsOn` collide query, as the five setter batches' do.
    pub fn set_scene_prim_materials(
        &self,
        materials: Vec<(u32, f32, f32)>,
    ) -> Result<usize, NativeError> {
        self.with_scene(move |scene| {
            scene.admit_batch(materials.len())?;
            Ok(materials
                .iter()
                .filter(|(local, friction, restitution)| {
                    scene.set_prim_material(*local, *friction, *restitution)
                })
                .count())
        })
    }

    /// `PhysicsActor.MovedByKeyframedMotion` (`JoltPrim.Kinematic.cs`
    /// 101–126): the hint that keyframed motion is moving a part now. Core
    /// plays llSetKeyframedMotion: the hint goes on before the motion and off
    /// at its last tick, and the pose sets in between go through
    /// [`Self::scene_prim_keyframed_pose`]. `false` answers every refusal the
    /// pin makes silently — a part the scene does not hold, a welded child or
    /// a root with children, a physical, phantom or volume-detect part,
    /// `[Jolt] KeyframedMotionCarriesRiders` off, and a hint state already
    /// the one asked for. Q195 (P3.75); the recording is
    /// `fixtures/jolt-record/shuttle-keyframed-0.txt`.
    pub fn scene_prim_keyframed(&self, local: u32, on: bool) -> Result<bool, NativeError> {
        self.with_scene(move |scene| Ok(scene.set_prim_keyframed(local, on)))
    }

    /// The Position set on a moving support (`JoltPrim.cs` 1059 →
    /// `NoteKinematicPose`, `JoltPrim.Kinematic.cs` 172–189): the pose is
    /// recorded for the next heartbeat's covered time, and the body itself is
    /// left to the step the heartbeat runs. `false` answers a pose that is not
    /// a number, a part the scene does not hold or that is not a moving
    /// support, and a pose equal to the one the object cache holds. Q195
    /// (P3.75).
    pub fn scene_prim_keyframed_pose(
        &self,
        local: u32,
        position: [f32; 3],
    ) -> Result<bool, NativeError> {
        self.with_scene(move |scene| Ok(scene.note_prim_pose(local, position)))
    }

    /// `SceneObjectPart.SetFloatOnWater` (`SceneObjectPart.cs` 3791–3797)
    /// forwarded to the actor: the flag goes to the actor only. Under Jolt
    /// the actor's `FloatOnWater` setter is the base virtual that does
    /// nothing (`PhysicsActor.cs` 541), so the call stores the flag nowhere
    /// and leaves every body bit-identical, submerged or not, at any water
    /// level (P3.88, Q575; the recording is
    /// `fixtures/jolt-record/float-on-water.txt`). The pin's
    /// `floatYN == 1` conversion, the script gate and the refusals are
    /// P4.G18.4's (Q533), which wires this seam.
    pub fn set_scene_prim_float_on_water(&self, local: u32, on: bool) -> Result<(), NativeError> {
        self.with_scene(move |scene| {
            scene.set_prim_float_on_water(local, on);
            Ok(())
        })
    }

    /// `JoltPrim.Friction` (`JoltPrim.cs` 1382–1390) per entry: a part's
    /// local id and its friction. A non-finite value is refused and the
    /// stored one stays; a finite one clamps to 0..=255. Returns how many
    /// entries found their prim. A batch past `physics.material-batch`, the
    /// scene's box slots, is refused before any setter runs.
    pub fn set_scene_prim_friction(&self, changes: Vec<(u32, f32)>) -> Result<usize, NativeError> {
        self.with_scene(move |scene| {
            scene.admit_batch(changes.len())?;
            Ok(changes
                .iter()
                .filter(|(local, value)| scene.set_prim_friction(*local, *value).found())
                .count())
        })
    }

    /// `JoltPrim.Restitution` (`JoltPrim.cs` 1392–1400) per entry: a part's
    /// local id and its restitution. A non-finite value is refused and the
    /// stored one stays; a finite one clamps to 0..=1. Returns how many
    /// entries found their prim. A batch past `physics.material-batch`, the
    /// scene's box slots, is refused before any setter runs.
    pub fn set_scene_prim_restitution(
        &self,
        changes: Vec<(u32, f32)>,
    ) -> Result<usize, NativeError> {
        self.with_scene(move |scene| {
            scene.admit_batch(changes.len())?;
            Ok(changes
                .iter()
                .filter(|(local, value)| scene.set_prim_restitution(*local, *value).found())
                .count())
        })
    }

    /// `JoltPrim.SetMaterial` (`JoltPrim.cs` 1402–1410) per entry: a part's
    /// local id and its `PRIM_MATERIAL` index, which the scene's
    /// `[Jolt] BasicForcesBehaviour` table selects. An index outside the
    /// table is ignored. Returns how many entries found their prim. A batch
    /// past `physics.material-batch`, the scene's box slots, is refused
    /// before any setter runs.
    pub fn set_scene_prim_presets(&self, changes: Vec<(u32, i32)>) -> Result<usize, NativeError> {
        self.with_scene(move |scene| {
            scene.admit_batch(changes.len())?;
            Ok(changes
                .iter()
                .filter(|(local, material)| scene.set_prim_preset(*local, *material).found())
                .count())
        })
    }

    /// The scene's `[Jolt] BasicForcesBehaviour`, which its `SetMaterial`
    /// table reads (`MaterialTableFor`, `JoltPrim.cs` 113–114). The materials
    /// recording switches the behaviour between the two preset tables; the C#
    /// scene reads its config field on every call, so this takes between
    /// calls too.
    pub fn set_scene_basic_forces(&self, behaviour: crate::BasicForces) -> Result<(), NativeError> {
        self.with_scene(move |scene| {
            scene.set_basic_forces(behaviour);
            Ok(())
        })
    }

    /// `JoltPrim.Density` (`JoltPrim.cs` 1292–1309) per entry: a part's local
    /// id and its density in simulator units. A non-finite value is refused
    /// and the stored one stays; a finite one clamps to 1..=22587. A child or
    /// a compound root marks its root for the next simulate's rebuild; any
    /// other body takes the new mass now. Returns how many entries found
    /// their prim. A batch past `physics.material-batch`, the scene's box
    /// slots, is refused before any setter runs.
    pub fn set_scene_prim_density(&self, changes: Vec<(u32, f32)>) -> Result<usize, NativeError> {
        self.with_scene(move |scene| {
            scene.admit_batch(changes.len())?;
            Ok(changes
                .iter()
                .filter(|(local, value)| scene.set_prim_density(*local, *value).found())
                .count())
        })
    }

    /// `JoltPrim.GravModifier` (`JoltPrim.cs` 1436–1447) per entry: a part's
    /// local id and its gravity multiplier. A non-finite value is refused and
    /// the stored one stays; a finite one clamps to −1..=28. A child stores
    /// the value and writes nothing; a root or lone body writes the script
    /// gravity factor to its body. Returns how many entries found their prim.
    /// A batch past `physics.material-batch`, the scene's box slots, is
    /// refused before any setter runs.
    pub fn set_scene_prim_gravity_modifiers(
        &self,
        changes: Vec<(u32, f32)>,
    ) -> Result<usize, NativeError> {
        self.with_scene(move |scene| {
            scene.admit_batch(changes.len())?;
            Ok(changes
                .iter()
                .filter(|(local, value)| scene.set_prim_gravity_modifier(*local, *value).found())
                .count())
        })
    }

    /// One placed part's state for the recording replay: see
    /// [`crate::native::RegionScene::prim_read`].
    #[cfg(test)]
    pub(crate) fn scene_prim_reads(
        &self,
        locals: &[u32],
    ) -> Result<Vec<Option<crate::native::PrimRead>>, NativeError> {
        let locals = locals.to_vec();
        self.with_scene(move |scene| Ok(locals.iter().map(|l| scene.prim_read(*l)).collect()))
    }

    /// One placed part's cook for the recording replay: see
    /// [`crate::native::RegionScene::prim_cook`]. The joltc subtype is the
    /// mirror of `JoltPrim.ShapeKind` (`JoltPrim.cs` 178), so a recording's
    /// `kind` lines compare against what Ferroan actually built; the hull
    /// count reads back only where the part's own shape is the compound — a
    /// cells part's shared unit cook sits behind a scaled wrapper whose
    /// base no joltc accessor reaches.
    #[cfg(test)]
    pub(crate) fn scene_prim_cook(
        &self,
        locals: &[u32],
    ) -> Result<Vec<Option<crate::native::PrimCook>>, NativeError> {
        let locals = locals.to_vec();
        self.with_scene(move |scene| Ok(locals.iter().map(|l| scene.prim_cook(*l)).collect()))
    }

    /// One part's actor readouts: the pose, velocity and spin its `JoltPrim`
    /// cache holds, its own mass and the mass its body's record holds, and its
    /// centre of mass (`JoltPrim.cs` 1046–1075, 1228–1237, 1453–1502). None
    /// for a local the scene does not hold.
    pub fn scene_prim_state(
        &self,
        local: u32,
    ) -> Result<Option<crate::ScenePrimState>, NativeError> {
        self.with_scene(move |scene| Ok(scene.prim_state(local)))
    }

    /// `GetShapeDensity` for the shape one part holds
    /// (`JoltPhysicsBackend.cs` 2744–2756): a hull compound answers its
    /// first hull's density, a convex shape its own, and every other shape
    /// zero. None for a local the scene does not hold.
    pub fn scene_shape_density(&self, local: u32) -> Result<Option<f32>, NativeError> {
        self.with_scene(move |scene| Ok(scene.shape_density(local)))
    }

    /// Several placed parts' actor readouts in one worker round trip, the
    /// results in `locals` order. The computed branch of
    /// `SceneObjectGroup.GetInertiaData` reads every part's mass and centre of
    /// mass, so a linkset read must not cost one round trip per part. A local
    /// the scene does not hold is `None`, as in the single read above.
    pub fn scene_prim_states(
        &self,
        locals: &[u32],
    ) -> Result<Vec<Option<crate::ScenePrimState>>, NativeError> {
        let locals = locals.to_vec();
        self.with_scene(move |scene| Ok(locals.iter().map(|l| scene.prim_state(*l)).collect()))
    }

    /// `PhysicsActor.SetInertiaData` (`PhysicsActor.cs` 643–645), which the
    /// Jolt module does not override: the base virtual is empty, so the call
    /// is accepted and writes nothing. A stored override never reaches the
    /// body — its mass, centre of mass and inertia tensor stay the ones it was
    /// created with. The machinery a module that applied the override would
    /// reach for is `SetBodyMass` (`JoltPhysicsBackend.cs` 2372–2396), and
    /// nothing on this path calls it. An unknown local is accepted the way
    /// C#'s `pa?.SetInertiaData` skips a part with no actor.
    pub fn set_inertia_data(&self, _local: u32, _data: &InertiaData) -> Result<(), NativeError> {
        Ok(())
    }

    /// The two live counts `Run.Capacity` reports
    /// (`JoltPhysicsBackend.cs` 4995–4996): the system's body count and the
    /// shape handle table's live count.
    pub fn scene_counts(&self) -> Result<crate::SceneCounts, NativeError> {
        self.with_scene(|scene| Ok(scene.scene_counts()))
    }

    /// `link` on a part (`JoltPrim.cs` 1993–1996 and 2028–2042): the child
    /// records its root and the root is marked dirty, so the weld waits for the
    /// next heartbeat and the child keeps the body, pose and velocity it has
    /// until then. False for a part the scene does not hold, a root that is
    /// gone, a part that is not dynamic, and one already welded.
    pub fn link_scene_prim(&self, child: u32, root: u32) -> Result<bool, NativeError> {
        self.with_scene(move |scene| Ok(scene.link_prim(child, root)))
    }

    /// `delink` on a welded part (`JoltPrim.cs` 2001–2020): it takes its own
    /// body where its root has carried it, at the root's velocity plus the
    /// cross of the root's spin and its offset from the root, and with the
    /// root's spin. The root's compound is released at the next heartbeat. A
    /// part whose `link` the drain has not run yet cancels the pending link
    /// instead and keeps the body it has (2003–2016). False for a part that is
    /// not welded and not pending, and for one the body table will not admit.
    pub fn delink_scene_prim(&self, local: u32) -> Result<bool, NativeError> {
        self.with_scene(move |scene| Ok(scene.delink_prim(local)))
    }

    /// `RotationalVelocity` on a part (`JoltPrim.cs` 1594–1605): a script's
    /// spin reaches the body the engine steps. A spin that is not a number is
    /// refused and leaves the last one. False for a local the scene does not
    /// hold.
    pub fn set_scene_prim_angular(
        &self,
        local: u32,
        angular: [f32; 3],
    ) -> Result<bool, NativeError> {
        self.with_scene(move |scene| Ok(scene.set_prim_angular(local, angular)))
    }

    /// The speed a script's `llSetVelocity` reaches a placed part
    /// (`SetBodyLinearVelocity`, `JoltPhysicsBackend.cs` 2380–2392, Pin9):
    /// Jolt wakes a sleeping body whose new speed is not near zero. A speed
    /// that is not a number is refused and leaves the last one. False for a
    /// local the scene does not hold.
    pub fn set_scene_prim_linear(&self, local: u32, linear: [f32; 3]) -> Result<bool, NativeError> {
        self.with_scene(move |scene| Ok(scene.set_prim_linear(local, linear)))
    }

    /// `RecreateBody` for one placed part (`JoltPrim.IsPhysical` 1168–1221):
    /// the toggle from static to physical and back, re-cooking the shape and
    /// carrying the transform and velocity over. `dynamics` is the frame's
    /// read of the part's material for a toggle to physical, and it replaces
    /// the actor's stored fields under the setters' own clamp and refuse
    /// rules; the body is built from the actor either way — `None` rebuilds
    /// at the actor's stored density, gravity modifier and buoyancy, as
    /// `CreateBodyInternal` reads them off the part (`JoltPrim.cs` 585, 592).
    /// A toggle to physical also runs the complexity check the pin's setter runs
    /// after its recreate (`JoltPrim.cs` 1183–1185), so a part made physical
    /// whose group total crosses `[Jolt] MaxPhysicalComplexity` raises its owner
    /// alert through [`RegionScene::drain_complexity_refusals`]; a toggle to
    /// non-physical is not checked, as the pin's `if (value)` leaves it.
    /// Returns what the new body reports and what the recreate carried, or
    /// `applied: false` when the part is not placed, its flag did not change,
    /// or it is a welded root, whose compound is P3.12b.
    pub fn set_scene_prim_physical(
        &self,
        local: u32,
        physical: bool,
        dynamics: Option<crate::PrimDynamics>,
    ) -> Result<crate::PrimToggle, NativeError> {
        self.with_scene(move |scene| scene.set_prim_physical(local, physical, dynamics))
    }

    /// What one placed part's body reports now, or `None` when the part is
    /// not in the scene: its handle, layer, motion, sensor bit, pose and the
    /// cook facts its entry stores.
    pub fn scene_prim_body_state(
        &self,
        local: u32,
    ) -> Result<Option<crate::PrimBodyState>, NativeError> {
        self.with_scene(move |scene| Ok(scene.prim_body_state(local)))
    }

    /// The mass one placed part's built body holds, read back from the
    /// backend's motion properties, or `None` when the part is not placed or
    /// its body is not dynamic. The live-body counterpart of the pin's
    /// `JoltPrim.Mass` for a lone dynamic body (`JoltPrim.cs` 1228–1236),
    /// which reads the backend's creation-time record (`GetBodyMass`,
    /// `JoltPhysicsBackend.cs` 2518–2523); a test that pins the material a
    /// recreate reads compares this against the bits the pin recorded for the
    /// same part.
    pub fn scene_prim_mass(&self, local: u32) -> Result<Option<f32>, NativeError> {
        self.with_scene(move |scene| Ok(scene.prim_mass(local)))
    }

    /// `JoltPrim.AddForce` for one placed part (`JoltPrim.cs` 2185–2197,
    /// Pin9): a push takes the force times the scene's push scale, anything
    /// else divides it by the last stored step, and a part that links to a
    /// root lands on the root's compound, as the pin delegates. The force
    /// accumulates and is consumed by the next step; a sleeping body wakes.
    /// A root whose linkset rebuild is pending holds the scaled force for the
    /// body that rebuild makes and the drain gives it to the new body before
    /// the step (`JoltPrim.cs` 2475–2478, Pin10), which is the window a
    /// `llSetStatus(STATUS_PHYSICS, TRUE)` and an `llApplyImpulse` in the same
    /// event lands in.
    ///
    /// # Errors
    /// As [`RegionScene::add_force`].
    pub fn add_scene_prim_force(
        &self,
        local: u32,
        force: [f32; 3],
        push: bool,
    ) -> Result<(), NativeError> {
        self.with_scene(move |scene| scene.add_force(local, force, push))
    }

    /// `JoltPrim.AddAngularForce` for one placed part (`JoltPrim.cs`
    /// 2199–2208, Pin9): a push torque lands as it comes, with no scale; an
    /// ordinary one is divided by the last stored step and cut to the spin
    /// `BodyMaxAngularSpeed` allows in one step — the cut is the only
    /// enforcement, Jolt 5.6 not clamping angular velocity while stepping. A
    /// root whose rebuild is pending holds the torque it computed, cut or not,
    /// for the body that rebuild makes (`JoltPrim.cs` 2490–2492, Pin10).
    ///
    /// # Errors
    /// As [`RegionScene::add_angular_force`].
    pub fn add_scene_prim_angular_force(
        &self,
        local: u32,
        torque: [f32; 3],
        push: bool,
    ) -> Result<(), NativeError> {
        self.with_scene(move |scene| scene.add_angular_force(local, torque, push))
    }

    /// `JoltPrim.LockAngularMotion` for one placed part (`JoltPrim.cs`
    /// 2150–2155, Pin9): one of the six axis-lock and unlock controls. A
    /// child forwards to its root, and the root masks the byte with 0x0E
    /// (`axisSelect`'s 0x02 X, 0x04 Y, 0x08 Z, set = locked), stores it and
    /// writes it to the body: a locked axis gets an infinite inertia, so a
    /// fixed backend impulse that would spin a free body does not spin a
    /// locked one, and locking stops a turning body (`SetBodyRotationLocks`'
    /// zero rule, `JoltPhysicsBackend.cs` 2511–2514). The byte survives the
    /// part's next body — a rebuild, a re-place or a physicality toggle
    /// re-applies it (`JoltPrim.cs` 650–651, 894–895).
    ///
    /// # Errors
    /// As [`RegionScene::add_force`].
    pub fn lock_scene_prim_angular_motion(
        &self,
        local: u32,
        axislocks: u8,
    ) -> Result<(), NativeError> {
        self.with_scene(move |scene| scene.lock_angular_motion(local, axislocks))
    }

    /// Sample dynamic bodies in insertion order after any preceding heartbeat.
    pub fn scene_dynamic_bodies(&self) -> Result<Vec<SceneBodyState>, NativeError> {
        self.with_scene(|scene| {
            Ok(scene
                .read_more()?
                .into_iter()
                .map(|(pose, _)| pose)
                .collect())
        })
    }

    /// The backend contact reports the region scene pushed during the
    /// heartbeats since the last drain, in push order (`PushContact`,
    /// `JoltPhysicsBackend.cs` 1607–1680, Pin9). A drain empties the ring;
    /// a report past its cap is counted as `physics.contacts` and not held.
    pub fn scene_contacts(&self) -> Result<Vec<crate::SceneContactReport>, NativeError> {
        self.with_scene(|scene| Ok(scene.drain_contacts()))
    }

    /// The begins the fast-body sensor sweep has raised that the engine did
    /// not (`SensorCrossingsRaised`, `JoltPhysicsBackend.cs` 3483–3485,
    /// Pin9): the counter the `fast-body` recording reads per beat.
    pub fn scene_sensor_crossings(&self) -> Result<u64, NativeError> {
        self.with_scene(|scene| Ok(scene.sensor_crossings()))
    }

    /// The complexity refusals `CheckComplexityLimit` (`JoltPrim.cs`
    /// 318–332) has raised since the last drain: the objects whose compound
    /// hull count crossed `[Jolt] MaxPhysicalComplexity`, each with the
    /// count, the configured limit and the detail `RaiseComplexityError`
    /// carries (`JoltPrim.cs` 330). The frame drains them after every sync
    /// that can raise one. A refusal past the ring cap is counted as
    /// `physics.complexity-refusals` and not held.
    ///
    /// Unlike the other scene reads, this one does not create the region
    /// scene: a worker that holds none has raised nothing, and the frame's
    /// first hand-off must not initialise Jolt for a region that places no
    /// prim. The startup sync of restored groups raises refusals the dirty
    /// sync that follows does not, so the frame cannot gate the drain on
    /// having synced something.
    pub fn scene_complexity_refusals(&self) -> Result<Vec<crate::ComplexityRefusal>, NativeError> {
        let (tx, rx) = mpsc::channel();
        self.share
            .try_post(Job::Scene(Box::new(move |engine| {
                let refusals = engine
                    .scene
                    .as_mut()
                    .map(RegionScene::drain_complexity_refusals)
                    .unwrap_or_default();
                let _ = tx.send(refusals);
            })))
            .map_err(NativeError::Refused)?;
        rx.recv()
            .map_err(|_| NativeError::Refused(Refusal::Stopped))
    }

    /// Test-only: whether this worker's engine already holds a region scene.
    ///
    /// [`Self::scene_complexity_refusals`] must not create one while every
    /// other scene read creates it lazily, and `Engine.scene` is private, so
    /// this is the only observable of that contract.
    #[cfg(test)]
    pub(crate) fn scene_exists(&self) -> Result<bool, NativeError> {
        let (tx, rx) = mpsc::channel();
        self.share
            .try_post(Job::Scene(Box::new(move |engine| {
                let _ = tx.send(engine.scene.is_some());
            })))
            .map_err(NativeError::Refused)?;
        rx.recv()
            .map_err(|_| NativeError::Refused(Refusal::Stopped))
    }

    /// Test-only: the scene's step timing the prim-level force paths read
    /// (`JoltScene.cs` 160, 175–177) — the last stored step and the push
    /// scale — so a wiring test ties the heartbeat handler's store to the
    /// words the recording carries. Like [`Self::scene_exists`] it reads
    /// without creating a scene: a worker that holds none reports the pin's
    /// own initial values.
    #[cfg(test)]
    pub(crate) fn scene_step_timing(&self) -> Result<(f32, f32), NativeError> {
        let (tx, rx) = mpsc::channel();
        self.share
            .try_post(Job::Scene(Box::new(move |engine| {
                let timing = engine
                    .scene
                    .as_ref()
                    .map_or((0.0909, 1.0), |scene| scene.step_timing());
                let _ = tx.send(timing);
            })))
            .map_err(NativeError::Refused)?;
        rx.recv()
            .map_err(|_| NativeError::Refused(Refusal::Stopped))
    }

    /// Create a static analytic prim with the local identifier used in query replies.
    pub fn add_scene_static(
        &self,
        kind: crate::AnalyticKind,
        size: [f32; 3],
        position: [f32; 3],
        local: u32,
    ) -> Result<(), NativeError> {
        self.with_scene(move |scene| {
            scene.add_analytic_static(kind, size, position, u64::from(local))
        })
    }

    /// Cast the closest-hit query on this worker's populated region.
    pub fn scene_ray(
        &self,
        origin: [f32; 3],
        direction: [f32; 3],
        length: f32,
        filter: u32,
    ) -> Result<Option<crate::SceneRayHit>, NativeError> {
        self.with_scene(move |scene| scene.ray_cast(origin, direction, length, filter))
    }

    /// Return at most `limit` distinct hits in increasing distance order.
    pub fn scene_rays(
        &self,
        origin: [f32; 3],
        direction: [f32; 3],
        length: f32,
        filter: u32,
        limit: usize,
    ) -> Result<Vec<crate::SceneRayHit>, NativeError> {
        if limit > crate::native::RAY_COLLECT_CAP {
            ferroan_diag::refuse(
                ferroan_diag::PHYSICS_SCENE_RAY_HITS,
                Kind::Hard,
                crate::native::RAY_COLLECT_CAP as u64,
                limit as u64,
                "physics.scene",
            );
            return Err(NativeError::Bounds);
        }
        self.with_scene(move |scene| {
            let mut hits = vec![crate::SceneRayHit::default(); limit];
            let kept = scene.ray_cast_all(origin, direction, length, filter, &mut hits)?;
            hits.truncate(kept);
            Ok(hits)
        })
    }

    fn with_scene<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut RegionScene) -> Result<T, NativeError> + Send + 'static,
    ) -> Result<T, NativeError> {
        let (tx, rx) = mpsc::channel();
        self.share
            .try_post(Job::Scene(Box::new(move |engine| {
                let result = (|| {
                    if engine.scene.is_none() {
                        let settings = engine.scene_settings.ok_or(NativeError::Bounds)?;
                        let mut scene = RegionScene::new(settings)?;
                        // Q161: the region's vehicle settings and the
                        // ground-gravity fudge, read once as
                        // `JoltScene.Initialise` reads them (`JoltScene.cs`
                        // 406), before any vehicle is registered.
                        scene.with_vehicle_settings(
                            engine.vehicle_settings.clone(),
                            engine.vehicle_ground_gravity,
                        );
                        engine.scene = Some(scene);
                    }
                    work(engine.scene.as_mut().ok_or(NativeError::System)?)
                })();
                let _ = tx.send(result);
            })))
            .map_err(NativeError::Refused)?;
        rx.recv()
            .map_err(|_| NativeError::Refused(Refusal::Stopped))?
    }

    /// Create one [`PhysicsSystem`] on this thread and drop it there.
    pub fn create_and_drop_system(&self) -> Result<(), NativeError> {
        self.share.create_and_drop_system()
    }

    /// Runs `work` on this physics thread and returns what it returns.
    #[cfg(test)]
    pub(crate) fn on_thread<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, Refusal> {
        let (result_tx, result_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel();
        let job = Job::Work {
            work: Box::new(move || {
                let _ = result_tx.send(work());
            }),
            done: done_tx,
        };
        self.share.try_post(job)?;
        match done_rx.recv() {
            Ok(()) => {}
            Err(_) => return Err(Refusal::Stopped),
        }
        match result_rx.recv() {
            Ok(value) => Ok(value),
            Err(_) => Err(Refusal::Stopped),
        }
    }
}

impl Drop for Physics {
    fn drop(&mut self) {
        self.share.stopping.store(true, Ordering::Release);
        self.share.poke();
        // Detach. Callers wait on a reply channel, not on this join.
        drop(self.thread.take());
    }
}

impl Engine {
    fn from_load(
        loaded: &JoltLoad,
        stopping: Arc<AtomicBool>,
        stock: bool,
        clock: Option<Arc<dyn crate::ray_budget::RayClock>>,
    ) -> Self {
        // `JoltScene.CollisionSteps`, measured on the effective rate: a region
        // that substeps takes fewer solver slices per step. One backend step
        // gives every body this count (`JoltPhysicsBackend.cs` 5152), so the body
        // table and the region scene must not disagree about it.
        let collision_steps = crate::native::collision_steps_at(
            loaded.effective_step_rate,
            loaded.config.collision_steps,
            loaded.config.physics_step_collision_steps,
        );
        Self {
            scene: None,
            vehicle_settings: crate::vehicle_laws::VehicleSettings::from_config(&loaded.config),
            vehicle_ground_gravity: loaded.config.vehicle_ground_gravity_factor,
            scene_settings: SceneSettings::new(loaded.config.gravity, loaded.config.max_bodies)
                .ok()
                .map(|settings| {
                    settings
                        .with_two_sided_meshes(loaded.config.two_sided_mesh_collision)
                        .with_basic_forces(loaded.config.basic_forces_behaviour)
                        // `[Jolt] MaxPhysicalComplexity` (`JoltConfig.cs`
                        // 110–113, read by `JoltScene.cs` 92): 0 is no limit.
                        .with_max_physical_complexity(loaded.config.max_physical_complexity)
                        .with_avatar(
                            loaded.config.avatar_enhanced_edge_removal,
                            loaded.config.avatar_push_max_speed,
                            loaded.config.avatar_push_recovery,
                        )
                        // `[Jolt] BodyMaxAngularSpeed` (`JoltConfig.cs` 97–98):
                        // the spin cap `JoltPrim.LimitTorque` cuts an ordinary
                        // angular request to (`JoltPrim.cs` 1771).
                        .with_body_max_angular_speed(loaded.config.body_max_angular_speed)
                        // `[Jolt] KeyframedMotionCarriesRiders`
                        // (`JoltConfig.cs` 141): the hint arm of
                        // `KinematicWanted` (`JoltPrim.Kinematic.cs`
                        // 137–139) — Q195 (P3.75).
                        .with_keyframed_motion_carries_riders(
                            loaded.config.keyframed_motion_carries_riders,
                        )
                }),
            collision_steps,
            accumulator: SubstepAccumulator::new(loaded.effective_step_rate).ok(),
            total_steps: 0,
            last_count: 0,
            ready: false,
            effective_rate: loaded.effective_step_rate,
            heartbeat_seconds: loaded.heartbeat_seconds,
            stopping,
            camera_budget_ms: f64::from(loaded.config.camera_ray_budget_ms),
            ray_limits: CastLimits::from_config(&loaded.config),
            clock: clock.unwrap_or_else(|| Arc::new(crate::ray_budget::SystemClock::new())),
            budgets: crate::ray_budget::RayBudgets::new(),
            owner: {
                let mut owner = crate::body_flags::StepOwner::new(
                    [0.0, 0.0, loaded.config.gravity],
                    loaded.config.prim_linear_damping,
                    loaded.heartbeat_seconds,
                    u32::try_from(collision_steps).unwrap_or(0),
                    body_budget(loaded.config.max_bodies),
                );
                owner.jolt = loaded.config.clone();
                owner.inworldz_sizes =
                    loaded.config.basic_forces_behaviour == BasicForces::InWorldz;
                owner
            },
            dilation: DilationWindow::default(),
            last_simulate: None,
            stock,
            stock_index: None,
            stock_cache: None,
            stock_gone: false,
        }
    }

    fn pose(&self) -> Pose {
        Pose {
            ready: self.ready,
            last_count: self.last_count,
            total_steps: self.total_steps,
            time_dilation_bits: self.dilation.time_dilation().to_bits(),
            stock_box: self.stock_cache,
        }
    }

    /// Places the 1 m drop box once. A failed insert leaves the scenario off
    /// so a later heartbeat does not retry it.
    fn place_stock_box(&mut self) {
        if !self.stock || self.stock_gone || self.stock_index.is_some() {
            return;
        }
        let placed = crate::body_flags::PlacedBody {
            flags: crate::body_flags::FlagBody {
                physical: true,
                phantom: false,
                volume_detect: false,
                selected: false,
                kinematic: false,
            },
            position: STOCK_START,
            half: STOCK_HALF,
        };
        match self.owner.insert(placed) {
            Ok(_) => self.stock_index = Some(self.owner.len().saturating_sub(1)),
            Err(_) => self.stock = false,
        }
    }

    /// Copies the drop box pose into the fixed-size cache. A missing body
    /// clears the cache. A later body at the same index is not the drop box.
    fn remember_stock_box(&mut self) {
        let Some(index) = self.stock_index else {
            return;
        };
        let Some(view) = self.owner.view(index) else {
            self.stock_index = None;
            self.stock_cache = None;
            self.stock_gone = true;
            return;
        };
        self.stock_cache = Some(StockBox {
            position_bits: view.position.map(f32::to_bits),
            velocity_bits: view.velocity.map(f32::to_bits),
        });
    }

    /// The removed body was the drop box. The cache and the index go with it.
    fn forget_stock_at(&mut self, index: usize) {
        if self.stock_index == Some(index) {
            self.stock_index = None;
            self.stock_cache = None;
            self.stock_gone = true;
        }
    }

    /// `NoteHeartbeatGap`: the real gap since the previous heartbeat, in
    /// nanoseconds, over a frequency of one billion. A zero step against a
    /// positive gap stores dilation 0.
    fn note_dilation(&mut self, frame_seconds: f64) {
        let now = Instant::now();
        if let Some(last) = self.last_simulate {
            let ticks =
                i64::try_from(now.saturating_duration_since(last).as_nanos()).unwrap_or(i64::MAX);
            self.dilation
                .note_sample(frame_seconds as f32, ticks, 1_000_000_000);
        }
        self.last_simulate = Some(now);
    }

    fn take_steps(&mut self, frame_seconds: f64) -> Step {
        self.note_dilation(frame_seconds);
        let count = if let Some(accumulator) = self.accumulator.as_mut() {
            accumulator.advance(frame_seconds)
        } else {
            // `_substeps` is null: one backend step for the heartbeat.
            1
        };
        self.total_steps += i64::from(count);
        self.last_count = count;
        self.ready = true;
        Step {
            count,
            total_steps: self.total_steps,
            effective_rate: self.effective_rate,
            heartbeat_seconds: self.heartbeat_seconds,
            time_dilation_bits: self.dilation.time_dilation().to_bits(),
            stock_box: None,
        }
    }

    /// The duration of one backend step. A rate of zero uses the heartbeat.
    fn step_seconds(&self) -> f32 {
        match self.accumulator.as_ref() {
            Some(accumulator) => accumulator.step_seconds(),
            None => self.heartbeat_seconds,
        }
    }

    /// Both budgets' counters with the clock they are measured on, as
    /// `GetCapacityStats`' ray fields answer them (`JoltPhysicsBackend.RayCasts.cs`
    /// 368–377).
    fn budget_report(&self) -> crate::ray_budget::RayBudgetReport {
        crate::ray_budget::RayBudgetReport {
            stats: self.budgets.stats(),
            frequency: self.clock.frequency(),
        }
    }
}

/// `MaxBodies`, with zero meaning the Pin9 default of 65536.
fn body_budget(max_bodies: i32) -> u32 {
    if max_bodies <= 0 {
        65_536
    } else {
        u32::try_from(max_bodies).unwrap_or(u32::MAX)
    }
}

impl Share {
    fn heartbeat(&self, frame_seconds: f64, hold: Option<Hold>) -> Result<Step, Refusal> {
        self.heartbeat_held(frame_seconds, hold, Vec::new())
            .map_err(|(refusal, _held)| refusal)
    }

    fn heartbeat_held(
        &self,
        frame_seconds: f64,
        hold: Option<Hold>,
        held: Vec<HeldWork>,
    ) -> Result<Step, (Refusal, Vec<HeldWork>)> {
        if held.len() > REQUEST_QUEUE {
            refuse(
                PHYSICS_REQUEST_QUEUE,
                Kind::Hard,
                REQUEST_QUEUE as u64,
                held.len() as u64,
                "physics",
            );
            return Err((Refusal::Full, held));
        }
        let (tx, rx) = mpsc::channel();
        let job = Job::Heartbeat {
            frame_seconds,
            hold,
            reply: HeldReply::new(held, tx),
        };
        if let Err((refusal, job)) = self.post_heartbeat(job) {
            let held = match job {
                Job::Heartbeat { reply, .. } => reply.reclaim(),
                _ => Vec::new(),
            };
            return Err((refusal, held));
        }
        // A job the thread dropped unanswered answers through `HeldReply`'s
        // drop with its held work.
        rx.recv()
            .unwrap_or_else(|_| Err((Refusal::Stopped, Vec::new())))
    }

    /// The one-deep heartbeat path. A second heartbeat waits until the thread
    /// takes the one already waiting. It is not [`Refusal::Full`].
    fn post_heartbeat(&self, job: Job) -> Result<(), (Refusal, Job)> {
        match self.heartbeats.send(job) {
            Ok(()) => {
                self.poke();
                Ok(())
            }
            Err(mpsc::SendError(job)) => Err((Refusal::Stopped, job)),
        }
    }

    fn poke(&self) {
        let _ = self.wake.try_send(());
    }

    /// A full channel answers a miss and does not queue. Sending does not wake
    /// the thread: the heartbeat drains this channel.
    fn camera_ray(&self, ray: CameraRay) -> Receiver<CameraReply> {
        let (tx, rx) = mpsc::channel();
        if !crate::camera_ray::supports_ray(self.camera_budget_ms) {
            let _ = tx.send(crate::camera_ray::base_miss());
            return rx;
        }
        let pending = PendingRay { ray, reply: tx };
        match self.camera.try_send(pending) {
            Ok(()) => rx,
            Err(TrySendError::Full(pending)) => {
                refuse(
                    PHYSICS_CAMERA_RAY_BACKLOG,
                    Kind::Hard,
                    CAMERA_RAY_BACKLOG as u64,
                    CAMERA_RAY_BACKLOG as u64 + 1,
                    "physics",
                );
                let _ = pending.reply.send(queue_miss());
                rx
            }
            Err(TrySendError::Disconnected(pending)) => {
                let _ = pending.reply.send(queue_miss());
                rx
            }
        }
    }

    fn sample(&self) -> Result<Pose, Refusal> {
        self.call(|reply| Job::Sample { reply })
    }

    fn script_ray(&self) -> Result<RayReply, Refusal> {
        self.call(|reply| Job::ScriptRay { reply })
    }

    fn arrival_ray(
        &self,
        origin: [f32; 3],
        length: f32,
        count: u32,
    ) -> Result<Vec<crate::LandingHit>, Refusal> {
        self.call(|reply| Job::ArrivalRay {
            origin,
            length,
            count,
            reply,
        })
    }

    fn world_script_ray(
        &self,
        origin: [f32; 3],
        direction: [f32; 3],
        length: f32,
        count: u32,
    ) -> Result<crate::ray_casts::ScriptRayCast, Refusal> {
        self.call(|reply| Job::WorldScriptRay {
            origin,
            direction,
            length,
            count,
            reply,
        })
    }

    fn world_filtered_ray(
        &self,
        origin: [f32; 3],
        direction: [f32; 3],
        length: f32,
        count: u32,
        flags: u32,
    ) -> Result<crate::ray_casts::WorldCast, Refusal> {
        self.call(|reply| Job::WorldFilteredRay {
            origin,
            direction,
            length,
            count,
            flags,
            reply,
        })
    }

    fn actor_ray(
        &self,
        local: u32,
        origin: [f32; 3],
        direction: [f32; 3],
        length: f32,
        count: u32,
        flags: u32,
    ) -> Result<crate::ray_casts::WorldCast, Refusal> {
        self.call(|reply| Job::ActorRay {
            local,
            origin,
            direction,
            length,
            count,
            flags,
            reply,
        })
    }

    fn sit_ray(
        &self,
        local: u32,
        camera: [f32; 3],
        offset: [f32; 3],
        av_offset: [f32; 3],
    ) -> Result<crate::sit_ray::SitResponse, Refusal> {
        self.call(|reply| Job::SitRay {
            local,
            camera,
            offset,
            av_offset,
            reply,
        })
    }

    fn ray_budget_report(&self) -> Result<crate::ray_budget::RayBudgetReport, Refusal> {
        self.call(|reply| Job::RayBudgetReport { reply })
    }

    fn rez_ray(
        &self,
        origin: [f32; 3],
        direction: [f32; 3],
        length: f32,
        count: u32,
    ) -> Result<Vec<crate::RezHit>, Refusal> {
        self.call(|reply| Job::RezRay {
            origin,
            direction,
            length,
            count,
            reply,
        })
    }

    fn body(&self, create: bool) -> Result<BodyReply, Refusal> {
        if create {
            self.call(|reply| Job::CreateBody {
                placed: None,
                reply,
            })
        } else {
            self.call(|reply| Job::RemoveBody { reply })
        }
    }

    fn create_placed(&self, placed: crate::body_flags::PlacedBody) -> Result<BodyReply, Refusal> {
        self.call(|reply| Job::CreateBody {
            placed: Some(placed),
            reply,
        })
    }

    fn placed_views(&self) -> Result<Vec<crate::body_flags::StepView>, Refusal> {
        self.call(|reply| Job::ReadPlaced { reply })
    }

    fn edit_body(
        &self,
        index: usize,
        edit: BodyEdit,
    ) -> Result<crate::body_flags::ResizeReply, Refusal> {
        self.call(|reply| Job::EditBody { index, edit, reply })
    }

    fn shape_count(&self, index: usize) -> Result<Option<f32>, Refusal> {
        self.call(|reply| Job::ShapeCount { index, reply })
    }

    fn create_and_drop_system(&self) -> Result<(), NativeError> {
        let (tx, rx) = mpsc::channel();
        if let Err(refusal) = self.try_post(Job::Native { reply: tx }) {
            return Err(NativeError::Refused(refusal));
        }
        match rx.recv() {
            Ok(result) => result,
            Err(_) => Err(NativeError::Refused(Refusal::Stopped)),
        }
    }

    #[cfg(test)]
    fn enqueue_ray(&self) -> Result<Receiver<Result<RayReply, Refusal>>, Refusal> {
        let (tx, rx) = mpsc::channel();
        self.try_post(Job::ScriptRay { reply: tx })?;
        Ok(rx)
    }

    fn call<T>(
        &self,
        job_for: impl FnOnce(Sender<Result<T, Refusal>>) -> Job,
    ) -> Result<T, Refusal> {
        let (tx, rx) = mpsc::channel();
        self.try_post(job_for(tx))?;
        match rx.recv() {
            Ok(result) => result,
            Err(_) => Err(Refusal::Stopped),
        }
    }

    fn try_post(&self, job: Job) -> Result<(), Refusal> {
        match self.requests.try_send(job) {
            Ok(()) => {
                self.poke();
                Ok(())
            }
            Err(TrySendError::Full(_)) => {
                refuse(
                    PHYSICS_REQUEST_QUEUE,
                    Kind::Hard,
                    REQUEST_QUEUE as u64,
                    REQUEST_QUEUE as u64 + 1,
                    "physics",
                );
                Err(Refusal::Full)
            }
            Err(TrySendError::Disconnected(_)) => Err(Refusal::Stopped),
        }
    }
}

fn run(
    mut engine: Engine,
    heartbeats: Receiver<Job>,
    requests: Receiver<Job>,
    camera: Receiver<PendingRay>,
    wake: Receiver<()>,
) {
    enter_owner();
    loop {
        if engine.stopping.load(Ordering::Acquire) {
            drain(&mut engine, &heartbeats, &requests, &camera);
            break;
        }
        if let Some(job) = next_job(&heartbeats, &requests) {
            dispatch(&mut engine, job, &camera);
            continue;
        }
        if wake.recv().is_err() {
            drain(&mut engine, &heartbeats, &requests, &camera);
            break;
        }
    }
}

/// A waiting heartbeat, or else one request. Heartbeats are not behind the
/// request queue.
fn next_job(heartbeats: &Receiver<Job>, requests: &Receiver<Job>) -> Option<Job> {
    if let Ok(job) = heartbeats.try_recv() {
        return Some(job);
    }
    requests.try_recv().ok()
}

fn drain(
    engine: &mut Engine,
    heartbeats: &Receiver<Job>,
    requests: &Receiver<Job>,
    camera: &Receiver<PendingRay>,
) {
    while let Some(job) = next_job(heartbeats, requests) {
        dispatch(engine, job, camera);
    }
    crate::camera_ray::teardown(|| camera.try_recv().ok());
}

/// The scene, the `[Jolt]` values and the budget account one cast reads, all
/// borrowed from the engine the physics thread owns.
fn worker_cast(
    engine: &mut Engine,
) -> (
    Option<&mut RegionScene>,
    CastLimits,
    crate::ray_casts::RayCastAccount<'_>,
) {
    let limits = engine.ray_limits;
    let config = limits.config(engine.clock.frequency());
    (
        engine.scene.as_mut(),
        limits,
        crate::ray_casts::RayCastAccount {
            clock: &*engine.clock,
            budgets: &mut engine.budgets,
            config,
        },
    )
}

fn dispatch(engine: &mut Engine, job: Job, camera: &Receiver<PendingRay>) {
    match job {
        Job::Heartbeat {
            frame_seconds,
            hold,
            mut reply,
        } => {
            // `backend.BeginRayCastBudget()` is the first thing `Simulate` does
            // (`JoltScene.cs` 2794), before the linkset drain and the camera
            // rays, and at every `PhysicsStepRate`: both budgets' spent time and
            // the combined total start again, so a cast the last heartbeat
            // refused is admitted here.
            engine.budgets.begin_heartbeat();
            let held = reply.take_held();
            // `DrainDirtyLinksets` runs before `DrainCameraRays` and the step
            // (`JoltScene.cs` 2802–2803): a link or a delink recorded since the
            // last heartbeat welds or releases here, so a ray this heartbeat
            // casts meets the compound or the parts the recording has them in.
            if let Some(scene) = engine.scene.as_mut() {
                scene.drain_dirty_links();
            }
            // `DrainCameraRays` runs before the pending activation and the
            // step (`JoltScene.cs` 2803 and 3110), so each ray is cast against
            // the region scene as the last heartbeat left it.
            let start = Instant::now();
            let budget_ms = engine.camera_budget_ms;
            let limits = engine.ray_limits;
            let scene = &mut engine.scene;
            let budgets = &mut engine.budgets;
            let config = limits.config(engine.clock.frequency());
            let mut account = crate::ray_casts::RayCastAccount {
                clock: &*engine.clock,
                budgets,
                config,
            };
            crate::camera_ray::drain(
                || camera.try_recv().ok(),
                budget_ms,
                || i64::try_from(start.elapsed().as_nanos()).unwrap_or(i64::MAX),
                1_000_000_000,
                |ray| crate::camera_ray::cast(scene.as_mut(), ray, limits, &mut account),
            );
            if let Some(hold) = hold {
                pause(&hold, &engine.stopping);
            }
            // Rays and new bodies land before the step, as DrainCameraRays
            // and DrainPendingActivation do. A zero step still drains.
            // The drop box is placed only for the stock scenario, then read
            // after the backend step into a fixed-size cache.
            engine.place_stock_box();
            let bodies = accept_held(engine, held);
            let mut step = engine.take_steps(frame_seconds);
            let owner_dt = engine.step_seconds();
            // `JoltScene.cs` 2818 (single step) and 3115–3116 (substepping):
            // the step length and the push scale the prim-level force paths
            // divide by are stored at the top of every heartbeat's Simulate —
            // before the vehicle and script forces and before the backend
            // step, and before the substepping path checks whether any step
            // ran. `frame_seconds as f32` is the `Simulate` argument.
            let step_dt = engine
                .accumulator
                .as_ref()
                .map(SubstepAccumulator::step_seconds);
            if let Some(scene) = engine.scene.as_mut() {
                scene.note_step_timing(frame_seconds as f32, step_dt);
            }
            if step.count > 0 {
                // JoltScene.cs 3148 counts the heartbeat once it has taken a step,
                // and IsRegionLoading is that count at zero.
                engine.owner.mark_stepped();
            }
            if engine.owner.has_target() {
                if step.count <= 0 {
                    engine.owner.simulate(0, owner_dt);
                } else {
                    let mut pairs = std::collections::BTreeSet::new();
                    engine.owner.step_supports(owner_dt * step.count as f32);
                    for _ in 0..step.count {
                        engine.owner.drive_scene(owner_dt, &mut pairs);
                    }
                    engine.owner.publish_scores(&pairs);
                }
            } else {
                engine.owner.simulate(step.count, owner_dt);
            }
            let dt = engine
                .accumulator
                .as_ref()
                .map_or(frame_seconds as f32, SubstepAccumulator::step_seconds);
            let result = match engine.scene.as_mut() {
                Some(scene) if dt.is_finite() && dt > 0.0 => scene
                    .advance(step.count, dt, engine.collision_steps)
                    .map_err(|_| Refusal::Simulation),
                _ => Ok(()),
            };
            engine.remember_stock_box();
            step.stock_box = engine.stock_cache;
            reply_held_bodies(engine, bodies);
            reply.answer(result.map(|()| step));
        }
        Job::Sample { reply } => {
            // The step that was running has already finished: this thread
            // dispatches one job at a time, and a sample waits behind it.
            let _ = reply.send(Ok(engine.pose()));
        }
        Job::ScriptRay { reply } => {
            debug_assert!(on_physics_thread());
            let _ = reply.send(Ok(RayReply { hit: false }));
        }
        Job::ArrivalRay {
            origin,
            length,
            count,
            reply,
        } => {
            debug_assert!(on_physics_thread());
            // The gone region scene and a cast the budget refuses or cuts
            // short both answer no hits, as the five-argument entry gives
            // them (`JoltScene.cs` 2283–2284, `RayCasts.cs` 320–330).
            let scene = engine.scene.as_mut();
            let limits = engine.ray_limits;
            let config = limits.config(engine.clock.frequency());
            let mut account = crate::ray_casts::RayCastAccount {
                clock: &*engine.clock,
                budgets: &mut engine.budgets,
                config,
            };
            let hits = crate::landing_ray::landing_cast(
                scene,
                origin,
                length,
                count,
                limits,
                &mut account,
            );
            let _ = reply.send(Ok(hits));
        }
        Job::RezRay {
            origin,
            direction,
            length,
            count,
            reply,
        } => {
            debug_assert!(on_physics_thread());
            // The same two answers as the arrival ray: the gone region scene
            // and a cast the budget refuses or cuts short both answer no
            // hits, as the five-argument entry gives them (`JoltScene.cs`
            // 2283–2284, `RayCasts.cs` 320–330).
            let (scene, limits, mut account) = worker_cast(engine);
            let hits = crate::rez_ray::rez_cast(
                scene,
                origin,
                direction,
                length,
                count,
                limits,
                &mut account,
            );
            let _ = reply.send(Ok(hits));
        }
        Job::WorldScriptRay {
            origin,
            direction,
            length,
            count,
            reply,
        } => {
            debug_assert!(on_physics_thread());
            let (scene, limits, mut account) = worker_cast(engine);
            // The four-argument caller is told a cast the region had no time left
            // for, or that ran out of it, as Second Life's
            // `RCERR_CAST_TIME_EXCEEDED`; the hits of a cast that did not run are
            // not reported (`JoltScene.cs` 2262–2264 and 2278–2279).
            let cast = crate::ray_casts::raycast_world_script(
                scene,
                origin,
                direction,
                length,
                count,
                limits,
                &mut account,
            );
            let _ = reply.send(Ok(cast));
        }
        Job::WorldFilteredRay {
            origin,
            direction,
            length,
            count,
            flags,
            reply,
        } => {
            debug_assert!(on_physics_thread());
            let (scene, limits, mut account) = worker_cast(engine);
            let cast = crate::ray_casts::raycast_world_filtered(
                scene,
                origin,
                direction,
                length,
                count,
                flags,
                limits,
                &mut account,
            );
            let _ = reply.send(Ok(cast));
        }
        Job::ActorRay {
            local,
            origin,
            direction,
            length,
            count,
            flags,
            reply,
        } => {
            debug_assert!(on_physics_thread());
            let (scene, limits, mut account) = worker_cast(engine);
            let cast = crate::ray_casts::raycast_actor(
                scene,
                local,
                origin,
                direction,
                length,
                count,
                flags,
                limits,
                &mut account,
            );
            let _ = reply.send(Ok(cast));
        }
        Job::SitRay {
            local,
            camera,
            offset,
            av_offset,
            reply,
        } => {
            debug_assert!(on_physics_thread());
            let (scene, limits, mut account) = worker_cast(engine);
            let answer = crate::sit_ray::sit_scene(
                scene,
                local,
                camera,
                offset,
                av_offset,
                limits,
                &mut account,
            );
            let _ = reply.send(Ok(answer));
        }
        Job::RayBudgetReport { reply } => {
            debug_assert!(on_physics_thread());
            let _ = reply.send(Ok(engine.budget_report()));
        }
        Job::CreateBody { placed, reply } => {
            debug_assert!(on_physics_thread());
            let result = if let Some(placed) = placed {
                match engine.owner.insert(placed) {
                    Ok(_) => Ok(BodyReply { changed: true }),
                    Err(crate::body_flags::InsertError::Full(full)) => {
                        refuse(
                            ferroan_diag::PHYSICS_MAX_BODIES,
                            Kind::Hard,
                            full.configured,
                            full.observed,
                            "physics.bodies",
                        );
                        Err(Refusal::Capacity)
                    }
                    Err(crate::body_flags::InsertError::Backend) => {
                        Ok(BodyReply { changed: false })
                    }
                }
            } else {
                Ok(BodyReply { changed: false })
            };
            let _ = reply.send(result);
        }
        Job::RemoveBody { reply } => {
            debug_assert!(on_physics_thread());
            let removed = engine.owner.len();
            let changed = engine.owner.remove_last();
            if changed {
                engine.forget_stock_at(removed.saturating_sub(1));
            }
            let _ = reply.send(Ok(BodyReply { changed }));
        }
        Job::ReadPlaced { reply } => {
            debug_assert!(on_physics_thread());
            let _ = reply.send(Ok(engine.owner.observed_views()));
        }
        Job::PlacedGravity { index, reply } => {
            debug_assert!(on_physics_thread());
            let _ = reply.send(Ok(engine.owner.gravity_factor(index)));
        }
        Job::PlacedGravitySet {
            index,
            factor,
            reply,
        } => {
            debug_assert!(on_physics_thread());
            let wrote = engine.owner.set_gravity_factor(index, factor);
            let _ = reply.send(Ok(wrote));
        }
        Job::PlacedAngular {
            index,
            angular,
            reply,
        } => {
            debug_assert!(on_physics_thread());
            let wrote = engine.owner.script_angular_velocity(index, angular);
            let _ = reply.send(Ok(wrote));
        }
        Job::ArmTarget {
            index,
            settings,
            reply,
        } => {
            debug_assert!(on_physics_thread());
            let armed = engine.owner.arm_at(index, settings);
            let _ = reply.send(Ok(armed));
        }
        Job::CommandTarget {
            index,
            command,
            reply,
        } => {
            debug_assert!(on_physics_thread());
            let applied = engine.owner.command_at(index, command);
            let _ = reply.send(Ok(applied));
        }
        Job::TargetFlags { index, reply } => {
            debug_assert!(on_physics_thread());
            let _ = reply.send(Ok(engine.owner.target_flags_at(index)));
        }
        Job::Scene(work) => work(engine),
        Job::Native { reply } => {
            let result = PhysicsSystem::new().map(drop);
            let _ = reply.send(result);
        }
        #[cfg(test)]
        Job::Work { work, done } => {
            debug_assert!(on_physics_thread());
            work();
            let _ = done.send(());
        }
        Job::EditBody { index, edit, reply } => {
            debug_assert!(on_physics_thread());
            let result = match edit {
                BodyEdit::Size(size) => engine.owner.set_size(index, size),
                BodyEdit::Position(position) => engine.owner.set_position(index, position),
                BodyEdit::Sphere => engine.owner.set_sphere(index),
                BodyEdit::Rotation(rotation) => engine.owner.set_rotation(index, rotation),
                BodyEdit::HoldStill(held) => engine.owner.set_held(index, held),
                BodyEdit::Physical(physical) => engine.owner.set_physical(index, physical),
                BodyEdit::Link {
                    position,
                    rotation,
                    size,
                } => engine.owner.link_part(index, position, rotation, size),
                BodyEdit::LinkedSize { part, size } => {
                    engine.owner.set_linked_size(index, part, size)
                }
            };
            let _ = reply.send(Ok(result));
        }
        Job::ShapeCount { index, reply } => {
            debug_assert!(on_physics_thread());
            let _ = reply.send(Ok(engine.owner.shape_count(index)));
        }
    }
}

/// One body accepted before the step. The reply waits for the post-step view.
struct HeldBody {
    index: usize,
    reply: Sender<Result<crate::body_flags::StepView, Refusal>>,
}

/// Answer every held ray, and insert every held body, before the step.
///
/// A ray misses: this owner does not cast. A full table refuses that body
/// through `physics.max-bodies` and stores nothing. A backend refusal answers
/// [`Refusal::Stopped`] and stores nothing.
fn accept_held(engine: &mut Engine, held: Vec<HeldWork>) -> Vec<HeldBody> {
    let mut accepted = Vec::new();
    for work in held {
        match work {
            HeldWork::Ray(reply) => {
                let _ = reply.send(Ok(RayReply { hit: false }));
            }
            HeldWork::Body { placed, reply } => match engine.owner.insert(placed) {
                Ok(_) => {
                    accepted.push(HeldBody {
                        index: engine.owner.len().saturating_sub(1),
                        reply,
                    });
                }
                Err(crate::body_flags::InsertError::Full(full)) => {
                    refuse(
                        ferroan_diag::PHYSICS_MAX_BODIES,
                        Kind::Hard,
                        full.configured,
                        full.observed,
                        "physics.bodies",
                    );
                    let _ = reply.send(Err(Refusal::Capacity));
                }
                Err(crate::body_flags::InsertError::Backend) => {
                    let _ = reply.send(Err(Refusal::Stopped));
                }
            },
        }
    }
    accepted
}

/// The view after the step. A missing index is [`Refusal::Stopped`].
fn reply_held_bodies(engine: &Engine, bodies: Vec<HeldBody>) {
    let views = engine.owner.views();
    for body in bodies {
        let result = match views.get(body.index).copied() {
            Some(view) => Ok(view),
            None => Err(Refusal::Stopped),
        };
        let _ = body.reply.send(result);
    }
}

fn pause(hold: &Hold, stopping: &AtomicBool) {
    let _ = hold.entered.send(());
    loop {
        if hold.release.try_recv().is_ok() {
            return;
        }
        if stopping.load(Ordering::Acquire) {
            let _ = hold.saw_stop.send(());
            let _ = hold.proceed.recv();
            return;
        }
        std::thread::park_timeout(Duration::from_millis(20));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::TryRecvError;
    use std::thread;
    use std::time::Instant;

    fn fixture() -> serde_json::Value {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/jolt/substeps.json");
        let text = std::fs::read_to_string(&path).expect("substeps fixture");
        serde_json::from_str(&text).expect("substeps json")
    }

    fn hex_u64(text: &str) -> u64 {
        u64::from_str_radix(text, 16).expect("hex")
    }

    fn hex_u32(text: &str) -> u32 {
        u32::from_str_radix(text, 16).expect("hex")
    }

    #[test]
    fn the_frame_tick_reads_the_pose_after_the_heartbeat() {
        let doc = fixture();
        let sequence = doc.get("sequence").expect("sequence");
        let heartbeat = f64::from_bits(hex_u64(
            sequence
                .get("heartbeat_f64_bits")
                .and_then(|value| value.as_str())
                .expect("bits"),
        ));
        let rate = f32::from_bits(hex_u32(
            sequence
                .get("rate_hz_bits")
                .and_then(|value| value.as_str())
                .expect("rate"),
        ));
        assert_eq!(rate.to_bits(), 0x4234_0000);
        assert_eq!(0.0909f32.to_bits(), 0x3dba_29c7);
        assert_eq!(heartbeat.to_bits(), f64::from(0.0909f32).to_bits());
        let physics = Physics::for_frame(0.0909).expect("thread");
        assert_eq!(physics.heartbeat_seconds().to_bits(), 0.0909f32.to_bits());
        assert_eq!(physics.effective_rate().to_bits(), rate.to_bits());
        let before = physics.sample().expect("sample before");
        assert!(!before.ready);
        let counts = sequence
            .get("counts")
            .and_then(|value| value.as_array())
            .expect("counts");
        assert_eq!(counts.len(), 1000);
        let fours = counts
            .iter()
            .filter(|count| count.as_i64() == Some(4))
            .count();
        let fives = counts
            .iter()
            .filter(|count| count.as_i64() == Some(5))
            .count();
        assert_eq!(fours, 910);
        assert_eq!(fives, 90);
        let mut total = 0i64;
        for count in counts {
            let expected = i32::try_from(count.as_i64().expect("count")).expect("i32");
            let pose = physics.frame_tick(heartbeat).expect("tick");
            total += i64::from(expected);
            assert!(pose.ready);
            assert_eq!(pose.last_count, expected);
            assert_eq!(pose.total_steps, total);
        }
        assert_eq!(total, 4090);
    }

    #[test]
    fn the_reader_uses_the_heartbeat_it_was_given() {
        let text = "[Startup]\nphysics = Jolt\nFrameTime = 0.0909\n[Jolt]\nPhysicsStepRate = 45\n";
        let config = Config::parse(text).expect("ini");
        let slow = Physics::start(&config, 0.01).expect("slow");
        assert_eq!(slow.heartbeat_seconds().to_bits(), 0.01f32.to_bits());
        assert_eq!(slow.effective_rate(), 0.0);
        let step = slow.heartbeat(f64::from(0.01f32)).expect("one step");
        assert_eq!(step.count, 1);
        assert_eq!(step.heartbeat_seconds.to_bits(), 0.01f32.to_bits());
        let region = Physics::start(&config, 0.0909).expect("region");
        assert_eq!(region.effective_rate().to_bits(), 45.0f32.to_bits());
        let step = region.heartbeat(f64::from(0.0909f32)).expect("four");
        assert_eq!(step.count, 4);
    }

    #[test]
    fn a_sample_during_the_step_waits_for_the_post_step_pose() {
        let physics = Physics::for_frame(0.0909).expect("thread");
        let share = physics.share.clone();
        let (hold, gates) = hold_pair();
        let worker = thread::spawn(move || share.heartbeat(f64::from(0.0909f32), Some(hold)));
        gates
            .entered
            .recv_timeout(Duration::from_secs(2))
            .expect("entered");
        let sampler = physics.share.clone();
        let (done_tx, done_rx) = mpsc::channel();
        let helper = thread::spawn(move || {
            let _ = done_tx.send(sampler.sample());
        });
        assert!(
            matches!(
                done_rx.recv_timeout(Duration::from_millis(50)),
                Err(mpsc::RecvTimeoutError::Timeout)
            ),
            "sample returned while the step was still held"
        );
        gates.release.send(()).expect("release");
        let pose = done_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("sample finished")
            .expect("pose");
        assert!(pose.ready);
        assert_eq!(pose.last_count, 4);
        assert_eq!(pose.total_steps, 4);
        helper.join().expect("helper");
        let step = worker.join().expect("worker").expect("step");
        assert_eq!(step.count, 4);
    }

    #[test]
    fn the_257th_caller_is_refused_and_does_not_wait() {
        let physics = Physics::for_frame(0.0909).expect("thread");
        let share = physics.share.clone();
        let (hold, gates) = hold_pair();
        let worker = thread::spawn(move || share.heartbeat(f64::from(0.0909f32), Some(hold)));
        gates
            .entered
            .recv_timeout(Duration::from_secs(2))
            .expect("entered");
        let mut waiting = Vec::with_capacity(REQUEST_QUEUE);
        for _ in 0..REQUEST_QUEUE {
            waiting.push(physics.share.enqueue_ray().expect("queued"));
        }
        let started = Instant::now();
        let extra = physics.share.enqueue_ray();
        let elapsed = started.elapsed();
        assert_eq!(extra.err(), Some(Refusal::Full));
        assert!(elapsed < Duration::from_millis(50), "{elapsed:?}");
        assert!(ferroan_diag::metrics().contains("physics.request-queue"));
        gates.release.send(()).expect("release");
        worker.join().expect("worker").expect("step");
        for rx in waiting {
            let reply = rx.recv_timeout(Duration::from_secs(2)).expect("ray");
            assert_eq!(reply, Ok(RayReply { hit: false }));
        }
    }

    /// The float-on-water forward dispatches. The scene setter it forwards
    /// to is the measured no-op (`PhysicsActor.FloatOnWater`,
    /// `PhysicsActor.cs` 523), and the recording replay drives the scene
    /// seam directly, so the post is the only observable
    /// `Physics::set_scene_prim_float_on_water` has — the access point
    /// P4.G18.4 (Q533) wires. With the worker held mid-step and the request
    /// queue full, the seam must answer the worker's refusal instead of
    /// `Ok(())`: a forward whose body skipped the post would pass every
    /// other float-on-water test and fail here (mutation (e) of the Q575
    /// found record).
    #[test]
    fn the_float_on_water_forward_answers_the_workers_refusal() {
        let physics = Physics::for_frame(0.0909).expect("thread");
        let share = physics.share.clone();
        let (hold, gates) = hold_pair();
        let worker = thread::spawn(move || share.heartbeat(f64::from(0.0909f32), Some(hold)));
        gates
            .entered
            .recv_timeout(Duration::from_secs(2))
            .expect("entered");
        let mut waiting = Vec::with_capacity(REQUEST_QUEUE);
        for _ in 0..REQUEST_QUEUE {
            waiting.push(physics.share.enqueue_ray().expect("queued"));
        }
        // The worker cannot take the post, so the seam answers its refusal.
        let refused = physics
            .set_scene_prim_float_on_water(1, true)
            .expect_err("the full queue refuses the post");
        assert!(
            matches!(refused, NativeError::Refused(Refusal::Full)),
            "{refused:?}"
        );
        gates.release.send(()).expect("release");
        worker.join().expect("worker").expect("step");
        for rx in waiting {
            let reply = rx.recv_timeout(Duration::from_secs(2)).expect("ray");
            assert_eq!(reply, Ok(RayReply { hit: false }));
        }
    }

    #[test]
    fn the_heartbeat_is_served_before_a_full_request_queue() {
        let physics = Physics::for_frame(0.0909).expect("thread");
        let share = physics.share.clone();
        let (hold, gates) = hold_pair();
        let worker = thread::spawn(move || share.heartbeat(f64::from(0.0909f32), Some(hold)));
        gates
            .entered
            .recv_timeout(Duration::from_secs(2))
            .expect("entered");
        let mut waiting = Vec::with_capacity(REQUEST_QUEUE);
        for _ in 0..REQUEST_QUEUE {
            waiting.push(physics.share.enqueue_ray().expect("queued"));
        }
        assert_eq!(physics.share.enqueue_ray().err(), Some(Refusal::Full));
        let second = physics.share.clone();
        let (hold_next, next) = hold_pair();
        let worker_next =
            thread::spawn(move || second.heartbeat(f64::from(0.0909f32), Some(hold_next)));
        assert!(
            matches!(
                next.entered.recv_timeout(Duration::from_millis(50)),
                Err(mpsc::RecvTimeoutError::Timeout)
            ),
            "second heartbeat ran before the held step finished"
        );
        gates.release.send(()).expect("release");
        next.entered
            .recv_timeout(Duration::from_secs(2))
            .expect("heartbeat served before the queued rays");
        assert!(matches!(waiting[0].try_recv(), Err(TryRecvError::Empty)));
        next.release.send(()).expect("release next");
        let first = worker.join().expect("worker").expect("step");
        let followed = worker_next.join().expect("next").expect("step");
        assert_eq!(first.count, 4);
        assert_eq!(followed.count, 4);
        assert_eq!(followed.total_steps, 8);
        for rx in waiting {
            rx.recv_timeout(Duration::from_secs(2))
                .expect("ray")
                .expect("ok");
        }
    }

    #[test]
    fn shutdown_answers_queued_callers_and_does_not_join() {
        let physics = Physics::for_frame(0.0909).expect("thread");
        let share = physics.share.clone();
        let (hold, gates) = hold_pair();
        let worker = thread::spawn(move || share.heartbeat(f64::from(0.0909f32), Some(hold)));
        gates
            .entered
            .recv_timeout(Duration::from_secs(2))
            .expect("entered");
        let mut waiting = Vec::new();
        for _ in 0..4 {
            waiting.push(physics.share.enqueue_ray().expect("queued"));
        }
        let late = physics.share.clone();
        drop(physics);
        gates
            .saw_stop
            .recv_timeout(Duration::from_secs(2))
            .expect("saw stop");
        assert!(matches!(waiting[0].try_recv(), Err(TryRecvError::Empty)));
        gates.proceed.send(()).expect("proceed");
        let step = worker.join().expect("worker").expect("step");
        assert_eq!(step.count, 4);
        for rx in waiting {
            assert_eq!(
                rx.recv_timeout(Duration::from_secs(2)).expect("queued"),
                Ok(RayReply { hit: false })
            );
        }
        // A caller that arrives once the thread has left must be refused
        // without waiting. A post that races the receiver's drop is answered
        // or disconnected, and the next post is the refusal.
        let started = Instant::now();
        let mut answer = late.enqueue_ray();
        while let Ok(rx) = answer {
            let _ = rx.recv_timeout(Duration::from_secs(2));
            answer = late.enqueue_ray();
            assert!(
                started.elapsed() < Duration::from_secs(2),
                "caller still waiting"
            );
        }
        let refused_at = Instant::now();
        assert_eq!(answer.err(), Some(Refusal::Stopped));
        assert!(
            refused_at.saturating_duration_since(started) < Duration::from_secs(2),
            "{:?}",
            started.elapsed()
        );
    }

    #[test]
    fn a_refused_system_create_carries_the_refusal() {
        let physics = Physics::for_frame(0.0909).expect("thread");
        let share = physics.share.clone();
        let (hold, gates) = hold_pair();
        let worker = thread::spawn(move || share.heartbeat(f64::from(0.0909f32), Some(hold)));
        gates
            .entered
            .recv_timeout(Duration::from_secs(2))
            .expect("entered");
        let mut waiting = Vec::with_capacity(REQUEST_QUEUE);
        for _ in 0..REQUEST_QUEUE {
            waiting.push(physics.share.enqueue_ray().expect("queued"));
        }
        let refused = physics.create_and_drop_system().expect_err("full");
        assert_eq!(refused, NativeError::Refused(Refusal::Full));
        assert_ne!(refused, NativeError::OffThread);
        gates.release.send(()).expect("release");
        worker.join().expect("worker").expect("step");
        for rx in waiting {
            rx.recv_timeout(Duration::from_secs(2))
                .expect("ray")
                .expect("ok");
        }
        let late = physics.share.clone();
        drop(physics);
        let started = Instant::now();
        loop {
            match late.create_and_drop_system() {
                Err(NativeError::Refused(Refusal::Stopped)) => break,
                Ok(()) | Err(NativeError::Refused(Refusal::Full)) => {}
                Err(error) => panic!("system create returned {error}"),
            }
            assert!(
                started.elapsed() < Duration::from_secs(2),
                "create still waiting"
            );
        }
    }

    #[test]
    fn rays_and_body_requests_are_answered_on_the_thread() {
        let physics = Physics::for_frame(0.0909).expect("thread");
        assert_eq!(physics.script_ray(), Ok(RayReply { hit: false }));
        // The worker has no region scene yet: the arrival ray answers no hits.
        assert_eq!(
            physics.arrival_ray([128.0, 128.0, 300.0], 275.0, 30),
            Ok(Vec::new())
        );
        assert_eq!(physics.create_body(), Ok(BodyReply { changed: false }));
        assert_eq!(physics.remove_body(), Ok(BodyReply { changed: false }));
        let placed = crate::PlacedBody {
            flags: crate::FlagBody {
                physical: true,
                phantom: false,
                volume_detect: false,
                selected: false,
                kinematic: false,
            },
            position: [80.0, 40.0, 30.5],
            half: [0.5, 0.5, 0.5],
        };
        assert_eq!(
            physics.create_placed(placed),
            Ok(BodyReply { changed: true })
        );
        physics.heartbeat(f64::from(0.0909f32)).expect("step");
        let views = physics.placed_views().expect("views");
        assert_eq!(views.len(), 1);
        assert!(views[0].awake);
        assert!(!views[0].pending);
        assert!(views[0].position[2] < 30.5);
        assert_eq!(views[0].events, 0);
        assert!(!views[0].subscribed);
    }

    #[test]
    fn zero_elapsed_steps_do_not_move_the_body() {
        let ini = "[Startup]\nphysics = Jolt\n[Jolt]\nPhysicsStepRate = 45\n";
        let config = Config::parse(ini).expect("ini");
        let physics = Physics::start(&config, 1.0 / 11.0).expect("thread");
        assert_eq!(physics.effective_rate().to_bits(), 45.0f32.to_bits());
        let placed = crate::PlacedBody {
            flags: crate::FlagBody {
                physical: true,
                phantom: false,
                volume_detect: false,
                selected: false,
                kinematic: false,
            },
            position: [80.0, 40.0, 30.5],
            half: [0.5, 0.5, 0.5],
        };
        physics.create_placed(placed).expect("placed");
        let born = physics.placed_views().expect("born");
        let first = physics.heartbeat(0.0).expect("zero");
        let second = physics.heartbeat(0.0).expect("zero again");
        let held = physics.placed_views().expect("held");
        assert_eq!(first.count, 0);
        assert_eq!(first.total_steps, 0);
        assert_eq!(second.count, 0);
        assert_eq!(second.total_steps, 0);
        assert_eq!(held[0].position[2].to_bits(), born[0].position[2].to_bits());
        assert_eq!(held[0].position[0].to_bits(), 80.0f32.to_bits());
        let one = physics.heartbeat(1.0 / 45.0).expect("one");
        let two = physics.heartbeat(1.0 / 45.0).expect("two");
        let moved = physics.placed_views().expect("moved");
        assert_eq!(one.count, 1);
        assert_eq!(two.count, 1);
        assert_eq!(two.total_steps, 2);
        assert!(moved[0].position[2] < held[0].position[2]);
    }

    /// One heartbeat that owes several fixed steps matches the same steps
    /// delivered one at a time. N steps of `dt` is not one step of `N * dt`.
    #[test]
    fn several_steps_in_one_heartbeat_match_single_steps() {
        let ini = "[Startup]\nphysics = Jolt\n[Jolt]\nPhysicsStepRate = 45\n";
        let config = Config::parse(ini).expect("ini");
        let placed = crate::PlacedBody {
            flags: crate::FlagBody {
                physical: true,
                phantom: false,
                volume_detect: false,
                selected: false,
                kinematic: false,
            },
            position: [80.0, 40.0, 30.5],
            half: [0.5, 0.5, 0.5],
        };
        let burst = Physics::start(&config, 0.0909).expect("burst");
        burst.create_placed(placed).expect("placed");
        let owed = burst.heartbeat(f64::from(0.0909f32)).expect("several");
        assert!(owed.count > 1, "heartbeat owed {}", owed.count);
        let burst_views = burst.placed_views().expect("burst views");
        let paced = Physics::start(&config, 0.0909).expect("paced");
        paced.create_placed(placed).expect("placed");
        let rate = paced.effective_rate();
        let step_seconds = f64::from((1.0 / f64::from(rate)) as f32);
        for _ in 0..owed.count {
            let one = paced.heartbeat(step_seconds).expect("one");
            assert_eq!(one.count, 1);
        }
        let paced_views = paced.placed_views().expect("paced views");
        assert_eq!(burst_views.len(), paced_views.len());
        for (left, right) in burst_views.iter().zip(paced_views.iter()) {
            for axis in 0..3 {
                assert_eq!(
                    left.position[axis].to_bits(),
                    right.position[axis].to_bits(),
                    "position {axis}"
                );
                assert_eq!(
                    left.velocity[axis].to_bits(),
                    right.velocity[axis].to_bits(),
                    "velocity {axis}"
                );
            }
        }
    }

    /// The worker's region scene carries the loaded `[Jolt]` vehicle settings
    /// and the ground-gravity fudge, the two `JoltScene.Initialise` reads off
    /// the region (`JoltScene.cs` 406). [`Physics::with_scene`] is the only
    /// production caller of `RegionScene::with_vehicle_settings`, and every
    /// vehicle-channel test in `native.rs` builds its scene and calls that
    /// method itself, so this is the only test that reaches the line a region
    /// runs. `VehicleSettings::default()` is SecondLife with the documented
    /// presets and a ground gravity of 1.0, which is what a scene made without
    /// the loaded section answers; the shipped section here is InWorldz with the
    /// legacy presets, and the other region's differs in the behaviour, the
    /// effective presets, the fudge and one numeric key, so no default reaches
    /// any of them by accident.
    #[test]
    fn the_loaded_jolt_section_reaches_the_scene_the_thread_makes() {
        let shipped = Config::parse("[Startup]\nphysics = Jolt\n[Jolt]\nPhysicsStepRate = 45\n")
            .expect("ini");
        let physics = Physics::start(&shipped, 1.0 / 11.0).expect("thread");
        // The scene is made by the first call that needs it, and the settings
        // are read as it is made.
        assert!(
            !physics.scene_exists().expect("the read"),
            "a started worker holds no scene"
        );
        physics
            .sync_scene_prims(Vec::new(), Vec::new())
            .expect("the scene");
        assert!(
            physics.scene_exists().expect("the read"),
            "the sync made one"
        );
        let (settings, ground) = physics.scene_vehicle_settings().expect("the read");
        assert_eq!(
            settings.behaviour,
            jolt_config::VehicleBehaviour::InWorldz,
            "the shipped `[Jolt] VehicleBehaviour`, not the Rust default's SecondLife"
        );
        assert_eq!(
            settings.presets,
            jolt_config::VehiclePresetSet::Legacy,
            "the effective presets under it, not the default's Documented"
        );
        assert_eq!(
            ground, 1.0,
            "the shipped `[Jolt] VehicleGroundGravityFactor`"
        );
        // A region whose own section differs in every one of them.
        let other = Config::parse(concat!(
            "[Startup]\nphysics = Jolt\n[Jolt]\nPhysicsStepRate = 45\n",
            "VehicleBehaviour = SecondLife\n",
            "VehicleGroundGravityFactor = 0.5\n",
            "VehicleRestSpeed = 0.75\n",
        ))
        .expect("ini");
        let region = Physics::start(&other, 1.0 / 11.0).expect("thread");
        region
            .sync_scene_prims(Vec::new(), Vec::new())
            .expect("the scene");
        let (settings, ground) = region.scene_vehicle_settings().expect("the read");
        assert_eq!(
            settings.behaviour,
            jolt_config::VehicleBehaviour::SecondLife,
            "the region's own `[Jolt] VehicleBehaviour`"
        );
        assert_eq!(
            settings.presets,
            jolt_config::VehiclePresetSet::Documented,
            "SecondLife with `[Jolt] VehiclePresets` unset is the documented set"
        );
        assert_eq!(
            ground, 0.5,
            "the region's own `[Jolt] VehicleGroundGravityFactor`"
        );
        assert!(
            (settings.rest_speed - 0.75).abs() <= f32::EPSILON,
            "a numeric vehicle key travels too: rest speed reads {}",
            settings.rest_speed
        );
    }

    #[test]
    fn a_configured_body_table_refuses_and_releases() {
        let _guard = crate::terrain::test_refusal_lock();
        let before = crate::terrain::test_refusals(ferroan_diag::PHYSICS_MAX_BODIES);
        let ini = "[Startup]\nphysics = Jolt\n[Jolt]\nMaxBodies = 2\n";
        let config = Config::parse(ini).expect("ini");
        let physics = Physics::start(&config, 1.0 / 11.0).expect("thread");
        let placed = crate::PlacedBody {
            flags: crate::FlagBody {
                physical: false,
                phantom: false,
                volume_detect: false,
                selected: false,
                kinematic: false,
            },
            position: [4.0, 5.0, 6.0],
            half: [0.5, 0.5, 0.5],
        };
        assert!(physics.create_placed(placed).expect("first").changed);
        assert!(physics.create_placed(placed).expect("second").changed);
        assert_eq!(
            physics.create_placed(placed).expect_err("third"),
            Refusal::Capacity
        );
        assert_eq!(
            crate::terrain::test_refusals(ferroan_diag::PHYSICS_MAX_BODIES),
            before + 1
        );
        assert!(physics.remove_body().expect("remove").changed);
        assert!(physics.create_placed(placed).expect("after").changed);
        assert_eq!(physics.placed_views().expect("views").len(), 2);
    }

    fn fixture_line<'a>(body: &'a str, key: &str) -> &'a str {
        body.lines()
            .find_map(|row| row.strip_prefix(key))
            .unwrap_or_else(|| panic!("missing {key}"))
    }

    /// Pin9 `CreateAndAddBody` on a table already at `MaxBodies` returns an
    /// invalid id and counts the failure (`JoltPhysicsBackend.cs` 4573-4582).
    /// The create-time owner meets the same full table: it refuses through
    /// `physics.max-bodies`, stores nothing and refuses again on the next call.
    /// On an open table the body is stored, and removing it before the next
    /// create keeps the live count at one, as the terrain swap does.
    #[test]
    fn the_create_time_table_replays_the_terrain_refusal() {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/jolt-record/terrain-refusal.txt");
        let text = std::fs::read_to_string(path).expect("terrain refusal");
        assert!(
            text.lines()
                .any(|row| row == "source JoltPhysicsBackend.cs 4573-4582")
        );
        let _guard = crate::terrain::test_refusal_lock();
        let placed = crate::PlacedBody {
            flags: crate::FlagBody {
                physical: false,
                phantom: false,
                volume_detect: false,
                selected: false,
                kinematic: false,
            },
            position: [10.0, 10.0, 10.0],
            half: [0.5, 0.5, 0.5],
        };
        let mut cases = 0u32;
        for chunk in text.split("\ncase ").skip(1) {
            let (name, body) = chunk.split_once('\n').expect("case");
            let max_bodies: u32 = fixture_line(body, "max_bodies ").parse().expect("max");
            let filled: usize = fixture_line(body, "filled ").parse().expect("filled");
            let live_before: usize = fixture_line(body, "live_before ").parse().expect("live");
            assert_eq!(filled, live_before, "{name}");
            let ini = format!("[Startup]\nphysics = Jolt\n[Jolt]\nMaxBodies = {max_bodies}\n");
            let config = Config::parse(&ini).expect("ini");
            let physics = Physics::start(&config, 1.0 / 11.0).expect("thread");
            for _ in 0..filled {
                assert!(
                    physics.create_placed(placed).expect("fill").changed,
                    "{name}"
                );
            }
            let base = crate::terrain::test_refusals(ferroan_diag::PHYSICS_MAX_BODIES);
            let first = physics.create_placed(placed);
            assert_eq!(
                first.is_err(),
                fixture_line(body, "missing_first ") == "true",
                "{name}"
            );
            if let Err(refusal) = &first {
                assert_eq!(*refusal, Refusal::Capacity, "{name}");
            }
            let failures_first: u64 = fixture_line(body, "failures_first ")
                .parse()
                .expect("first");
            assert_eq!(
                crate::terrain::test_refusals(ferroan_diag::PHYSICS_MAX_BODIES) - base,
                failures_first,
                "{name}"
            );
            let live_first: usize = fixture_line(body, "live_first ").parse().expect("live");
            assert_eq!(
                physics.placed_views().expect("views").len(),
                live_first,
                "{name}"
            );
            if first.is_ok() {
                assert!(physics.remove_body().expect("swap").changed, "{name}");
            }
            let swap = physics.create_placed(placed);
            assert_eq!(
                swap.is_err(),
                fixture_line(body, "missing_swap ") == "true",
                "{name}"
            );
            let failures_swap: u64 = fixture_line(body, "failures_swap ").parse().expect("swap");
            assert_eq!(
                crate::terrain::test_refusals(ferroan_diag::PHYSICS_MAX_BODIES) - base,
                failures_swap,
                "{name}"
            );
            let live_swap: usize = fixture_line(body, "live_swap ").parse().expect("live");
            assert_eq!(
                physics.placed_views().expect("views").len(),
                live_swap,
                "{name}"
            );
            cases += 1;
        }
        assert_eq!(cases, 2);
    }

    fn held_box() -> crate::PlacedBody {
        crate::PlacedBody {
            flags: crate::FlagBody {
                physical: true,
                phantom: false,
                volume_detect: false,
                selected: false,
                kinematic: false,
            },
            position: [80.0, 40.0, 30.5],
            half: [0.5, 0.5, 0.5],
        }
    }

    #[test]
    fn a_held_ray_and_body_run_on_the_step_that_follows() {
        let physics = Physics::for_frame(1.0 / 11.0).expect("thread");
        let (ray_tx, ray_rx) = mpsc::channel();
        let (body_tx, body_rx) = mpsc::channel();
        let pose = physics
            .frame_tick_held(
                1.0 / 11.0,
                vec![
                    HeldWork::Ray(ray_tx),
                    HeldWork::Body {
                        placed: held_box(),
                        reply: body_tx,
                    },
                ],
            )
            .expect("tick");
        assert!(pose.total_steps >= 1);
        assert_eq!(ray_rx.recv().expect("ray"), Ok(RayReply { hit: false }));
        let view = body_rx.recv().expect("body").expect("stored");
        assert!(view.position[2] < 30.5);
        assert!(view.awake);
        assert!(!view.pending);
    }

    #[test]
    fn a_zero_step_still_answers_held_work_and_leaves_the_pose() {
        let ini = "[Startup]\nphysics = Jolt\n[Jolt]\nPhysicsStepRate = 45\n";
        let config = Config::parse(ini).expect("ini");
        let physics = Physics::start(&config, 1.0 / 11.0).expect("thread");
        let (ray_tx, ray_rx) = mpsc::channel();
        let (body_tx, body_rx) = mpsc::channel();
        let pose = physics
            .frame_tick_held(
                0.0,
                vec![
                    HeldWork::Ray(ray_tx),
                    HeldWork::Body {
                        placed: held_box(),
                        reply: body_tx,
                    },
                ],
            )
            .expect("tick");
        assert_eq!(pose.last_count, 0);
        assert_eq!(pose.total_steps, 0);
        assert_eq!(ray_rx.recv().expect("ray"), Ok(RayReply { hit: false }));
        let view = body_rx.recv().expect("body").expect("stored");
        assert_eq!(view.position[2].to_bits(), 30.5f32.to_bits());
        assert_eq!(view.position[0].to_bits(), 80.0f32.to_bits());
    }

    #[test]
    fn a_held_list_past_the_request_queue_comes_back() {
        let physics = Physics::for_frame(1.0 / 11.0).expect("thread");
        let mut held = Vec::new();
        let mut waiting = Vec::new();
        for _ in 0..=REQUEST_QUEUE {
            let (tx, rx) = mpsc::channel();
            held.push(HeldWork::Ray(tx));
            waiting.push(rx);
        }
        let (refusal, returned) = physics.frame_tick_held(0.0, held).expect_err("over");
        assert_eq!(refusal, Refusal::Full);
        assert_eq!(returned.len(), REQUEST_QUEUE + 1);
        assert_eq!(waiting[0].try_recv(), Err(TryRecvError::Empty));
    }

    #[test]
    fn a_post_that_misses_the_worker_returns_the_held_work() {
        let physics = Physics::for_frame(1.0 / 11.0).expect("thread");
        let share = physics.share.clone();
        drop(physics);
        let started = Instant::now();
        loop {
            let (tx, _rx) = mpsc::channel();
            match share.heartbeat_held(0.0, None, vec![HeldWork::Ray(tx)]) {
                Err((Refusal::Stopped, returned)) => {
                    assert_eq!(returned.len(), 1);
                    break;
                }
                Ok(_) => {}
                Err((refusal, _)) => panic!("heartbeat returned {refusal}"),
            }
            assert!(
                started.elapsed() < Duration::from_secs(2),
                "worker still taking heartbeats"
            );
        }
    }

    #[test]
    fn a_heartbeat_left_in_the_slot_at_shutdown_returns_the_held_work() {
        // The post lands after the thread's last drain; the receiver then
        // drops the job unanswered.
        let (slot_tx, slot_rx) = mpsc::sync_channel(1);
        let (reply_tx, reply_rx) = mpsc::channel();
        let (ray_tx, ray_rx) = mpsc::channel();
        let job = Job::Heartbeat {
            frame_seconds: 0.0,
            hold: None,
            reply: HeldReply::new(vec![HeldWork::Ray(ray_tx)], reply_tx),
        };
        assert!(slot_tx.send(job).is_ok());
        drop(slot_rx);
        let (refusal, returned) = reply_rx.recv().expect("answered").expect_err("stopped");
        assert_eq!(refusal, Refusal::Stopped);
        assert_eq!(returned.len(), 1);
        assert_eq!(ray_rx.try_recv(), Err(TryRecvError::Empty));
    }

    #[test]
    fn the_first_heartbeat_is_full_dilation_and_a_later_zero_step_is_not() {
        let physics = Physics::for_frame(1.0 / 11.0).expect("thread");
        let first = physics.frame_tick(0.0).expect("first");
        assert_eq!(first.time_dilation_bits, 1.0f32.to_bits());
        std::thread::sleep(Duration::from_millis(20));
        let second = physics.frame_tick(0.0).expect("second");
        assert_eq!(second.time_dilation_bits, 0.0f32.to_bits());
    }

    /// An ordinary region never places the drop box.
    #[test]
    fn an_ordinary_region_omits_the_stock_box() {
        let physics = Physics::for_frame(1.0 / 11.0).expect("thread");
        let held = physics.frame_tick(0.0).expect("zero");
        assert!(held.ready);
        assert!(held.stock_box.is_none());
        let stepped = physics.frame_tick(f64::from(1.0f32 / 11.0)).expect("step");
        assert!(stepped.stock_box.is_none());
        assert!(physics.sample().expect("sample").stock_box.is_none());
        assert!(physics.placed_views().expect("views").is_empty());
    }

    /// A heartbeat that takes no backend step leaves the placed box where it
    /// was. The next sample is that same cached pose.
    #[test]
    fn a_zero_step_reply_keeps_the_stock_box() {
        let text = "[Startup]\nphysics = Jolt\n[Jolt]\nPhysicsStepRate = 45\n";
        let config = Config::parse(text).expect("ini");
        let physics = Physics::start_stock(&config, 1.0 / 11.0).expect("thread");
        let first = physics.frame_tick(0.0).expect("first");
        assert_eq!(first.last_count, 0);
        assert_eq!(first.total_steps, 0);
        let box_at_rest = first.stock_box.expect("placed");
        assert_eq!(box_at_rest.position_bits, STOCK_START.map(f32::to_bits));
        assert_eq!(box_at_rest.velocity_bits, [0; 3]);
        let second = physics.frame_tick(0.0).expect("second");
        assert_eq!(second.last_count, 0);
        assert_eq!(second.total_steps, 0);
        assert_eq!(second.stock_box, Some(box_at_rest));
        assert_eq!(
            physics.sample().expect("sample").stock_box,
            Some(box_at_rest)
        );
    }

    /// Removing the drop box clears the cache. An empty table does not keep
    /// the old pose, and a static body that reuses the index is not that box.
    #[test]
    fn removing_the_stock_box_clears_the_cached_pose() {
        let physics = Physics::for_stock_drop(1.0 / 11.0).expect("thread");
        let first = physics.frame_tick(f64::from(1.0f32 / 11.0)).expect("step");
        assert!(first.stock_box.is_some());
        assert!(physics.remove_body().expect("remove").changed);
        let empty = physics.frame_tick(f64::from(1.0f32 / 11.0)).expect("empty");
        assert!(empty.stock_box.is_none());
        assert!(physics.placed_views().expect("empty views").is_empty());
        let placed = crate::PlacedBody {
            flags: crate::FlagBody {
                physical: false,
                phantom: false,
                volume_detect: false,
                selected: false,
                kinematic: false,
            },
            position: [14.0, 31.0, 42.0],
            half: [0.5, 0.5, 0.5],
        };
        assert!(physics.create_placed(placed).expect("insert").changed);
        let reused = physics
            .frame_tick(f64::from(1.0f32 / 11.0))
            .expect("reused");
        assert!(reused.stock_box.is_none());
        let views = physics.placed_views().expect("views");
        assert_eq!(views.len(), 1);
        assert_eq!(views[0].position[0].to_bits(), 14.0f32.to_bits());
        assert_eq!(views[0].position[1].to_bits(), 31.0f32.to_bits());
        assert_eq!(views[0].position[2].to_bits(), 42.0f32.to_bits());
    }

    /// The replacement reuses the index before another heartbeat. The empty
    /// heartbeat is not what clears the cache: removal already did.
    #[test]
    fn replacing_the_stock_box_before_the_next_heartbeat_is_not_that_box() {
        let physics = Physics::for_stock_drop(1.0 / 11.0).expect("thread");
        let first = physics.frame_tick(f64::from(1.0f32 / 11.0)).expect("step");
        assert!(first.stock_box.is_some());
        assert!(physics.remove_body().expect("remove").changed);
        let placed = crate::PlacedBody {
            flags: crate::FlagBody {
                physical: false,
                phantom: false,
                volume_detect: false,
                selected: false,
                kinematic: false,
            },
            position: [14.0, 31.0, 42.0],
            half: [0.5, 0.5, 0.5],
        };
        assert!(physics.create_placed(placed).expect("insert").changed);
        assert!(physics.sample().expect("sample").stock_box.is_none());
        let views = physics.placed_views().expect("views");
        assert_eq!(views.len(), 1);
        assert_eq!(views[0].position[0].to_bits(), 14.0f32.to_bits());
        assert_eq!(views[0].position[1].to_bits(), 31.0f32.to_bits());
        assert_eq!(views[0].position[2].to_bits(), 42.0f32.to_bits());
        let reused = physics
            .frame_tick(f64::from(1.0f32 / 11.0))
            .expect("reused");
        assert!(reused.stock_box.is_none());
    }

    /// Samples before `land-start` are the pose read after the backend step.
    /// The pose is empty before the first reply. The contact sample is not
    /// continued free flight.
    #[test]
    fn the_stock_frame_reads_the_drop_box_after_the_reply() {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/jolt-record/drop");
        let samples = std::fs::read_to_string(root.join("samples.txt")).expect("samples");
        let events = std::fs::read_to_string(root.join("events.txt")).expect("events");
        let config = std::fs::read_to_string(root.join("config.txt")).expect("config");
        let provenance = std::fs::read_to_string(root.join("provenance.txt")).expect("provenance");
        assert_eq!(drop_header(&config, "Gravity "), "C11CE80A");
        assert_eq!(drop_header(&config, "PrimLinearDamping "), "3CA3D70A");
        assert_eq!(drop_header(&config, "CollisionSteps "), "6");
        let heartbeat = f32::from_bits(
            u32::from_str_radix(drop_header(&provenance, "simulate_dt_f32 "), 16).expect("dt"),
        );
        assert_eq!(heartbeat.to_bits(), 0x3DBA_2E8C);
        let contact = events
            .lines()
            .find(|line| line.contains("phase=land-start"))
            .map(|line| drop_token(line, "i").parse::<u32>().expect("index"))
            .expect("land-start");
        assert_eq!(contact, 11);
        let physics = Physics::for_stock_drop(heartbeat).expect("thread");
        let before = physics.sample().expect("before");
        assert!(!before.ready);
        assert!(before.stock_box.is_none());
        for index in 0..contact {
            let pose = physics.frame_tick(f64::from(heartbeat)).expect("tick");
            assert!(pose.ready);
            let body = pose.stock_box.expect("box");
            let sampled = physics
                .sample()
                .expect("sample")
                .stock_box
                .expect("sampled");
            assert_eq!(sampled, body);
            let line = samples
                .lines()
                .find(|line| line.starts_with(&format!("i={index} ")))
                .unwrap_or_else(|| panic!("sample {index}"));
            assert_eq!(
                body.position_bits,
                [
                    drop_bits(line, "px"),
                    drop_bits(line, "py"),
                    drop_bits(line, "pz"),
                ],
                "sample {index} position"
            );
            assert_eq!(
                body.velocity_bits,
                [
                    drop_bits(line, "vx"),
                    drop_bits(line, "vy"),
                    drop_bits(line, "vz"),
                ],
                "sample {index} velocity"
            );
            assert_eq!(drop_token(line, "touching"), "0");
        }
        let landed = physics.frame_tick(f64::from(heartbeat)).expect("contact");
        let landed_box = landed.stock_box.expect("landed box");
        let contact_line = samples
            .lines()
            .find(|line| line.starts_with("i=11 "))
            .expect("contact sample");
        assert_ne!(
            landed_box.velocity_bits[2],
            drop_bits(contact_line, "vz"),
            "contact is not free flight"
        );
    }

    fn drop_header<'a>(text: &'a str, key: &str) -> &'a str {
        text.lines()
            .find_map(|line| line.strip_prefix(key))
            .unwrap_or_else(|| panic!("missing {key}"))
            .trim()
    }

    fn drop_token<'a>(line: &'a str, key: &str) -> &'a str {
        let prefix = format!("{key}=");
        line.split_whitespace()
            .find_map(|word| word.strip_prefix(&prefix))
            .unwrap_or_else(|| panic!("missing {key}"))
    }

    fn drop_bits(line: &str, key: &str) -> u32 {
        u32::from_str_radix(drop_token(line, key), 16).expect("hex")
    }
}
