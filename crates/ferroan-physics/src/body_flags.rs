// Copyright (c) 2026 Legion Builds
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.PhysicsModules.Jolt/JoltPrim.cs
//   (BodyLayer 241-245, create-time inert body 594-640,
//    ActivatePending 664-668, ApplyStepState 679-720, selection 1856-1894,
//    HoldStill 1898-1906, ReleaseHold 1949-1962, HoldSelected 1968-1976, IsPhysical 1168-1218,
//    ApplyCollisionLayer 2257-2267,
//    CheckPhysicalSize 338-363, Size 1141-1153, Shape 1155-1164,
//    Rebuild 962-983, SetLoneBodyMass 1326-1331)
//   and
//   Source/OpenSim.Region.PhysicsModules.Jolt/JoltScene.cs
//   (DrainPendingActivation before the step, 2748-2811,
//    contact gather across substeps 3135-3154,
//    distinct pairs before the subscription filter 3295-3309)
//   and
//   Source/OpenSim.Region.PhysicsModules.Jolt.Backend/JoltPhysicsBackend.cs
//   (contact added 1425-1439, continuing-contact gate 1628-1635)
//   and
//   Source/OpenSim.Region.PhysicsModules.Jolt/CollisionFrameTracker.cs
//   (CountContact 113-120)
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4.
// This port remains available under MPL-2.0 and forms part of Ferroan's
// MIT-licensed work.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors.
// SPDX-License-Identifier: MPL-2.0

//! Create-time body flags.
//!
//! A new body is inserted asleep. A physical body is woken on the next
//! simulate unless selection is already holding it. Selection makes that
//! body kinematic and leaves it asleep, so it does not fall. Volume detect
//! is the sensor layer and wins over phantom. A phantom that is not a
//! volume detector touches terrain only. The subscriber event set is
//! P3.18a and is not required for the sensor score.
//!
//! The step reads pose and activation from the Jolt system and scores the
//! contact reports delivered during the update. It does not ask who is still
//! overlapping after the update returns. A newly added contact counts without
//! a subscription. A continuing contact counts only when a body wants events.
//! An ended contact does not count. The same pair in a later step of this
//! heartbeat is one score. A heartbeat whose step count is zero drains pending
//! activation and does not move a body. A count of N calls the backend N times,
//! each for one fixed step. Reports past `physics.contacts` are dropped. The
//! live set stops at `physics.max-bodies`.

mod pose_edit;
use pose_edit::SupportMove;

/// What the body collides with. `JoltPrim.BodyLayer`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BodyLayer {
    /// Non-physical prim.
    Static,
    /// Physical prim.
    Dynamic,
    /// Volume detect. Reports overlap and does not resolve it.
    Sensor,
    /// Phantom. Terrain only.
    Phantom,
    /// Keyframed non-physical prim.
    MovingStatic,
}

impl BodyLayer {
    /// The C# enum name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Static => "Static",
            Self::Dynamic => "Dynamic",
            Self::Sensor => "Sensor",
            Self::Phantom => "Phantom",
            Self::MovingStatic => "MovingStatic",
        }
    }
}

/// How the body moves. `BodyMotionType`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BodyMotion {
    /// Immovable.
    Static,
    /// Held or scripted. Gravity does not act.
    Kinematic,
    /// Full dynamics.
    Dynamic,
}

impl BodyMotion {
    /// The C# enum name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Static => "Static",
            Self::Kinematic => "Kinematic",
            Self::Dynamic => "Dynamic",
        }
    }
}

/// Flags known when the body is created.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlagBody {
    /// Physical prim.
    pub physical: bool,
    /// `STATUS_PHANTOM`.
    pub phantom: bool,
    /// `llVolumeDetect`. Wins over phantom.
    pub volume_detect: bool,
    /// Build-tool selection. Applied before the first simulate.
    pub selected: bool,
    /// Keyframed motion on a non-physical prim.
    pub kinematic: bool,
}

/// The body `CreateBodyInternal` inserts, after a create-time selection hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CreatedBody {
    /// Collision layer.
    pub layer: BodyLayer,
    /// Motion type after a create-time hold.
    pub motion: BodyMotion,
    /// Volume detect. The body reports overlap and does not resolve it.
    pub sensor: bool,
    /// Inserted asleep. `StartActive` is false.
    pub start_active: bool,
    /// Waiting for `DrainPendingActivation`. Physical bodies only.
    pub activation_pending: bool,
}

/// `DrainPendingActivation` / `ActivatePending`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wake {
    /// The pending flag is cleared for a body that was waiting.
    pub pending: bool,
    /// True when the body is activated. A selected body stays asleep.
    pub awake: bool,
}

/// Layer, motion and the inert insert. Selection is already applied.
#[must_use]
pub fn create_body(flags: FlagBody) -> CreatedBody {
    let layer = if flags.volume_detect {
        BodyLayer::Sensor
    } else if flags.phantom {
        BodyLayer::Phantom
    } else if flags.physical {
        BodyLayer::Dynamic
    } else if flags.kinematic {
        BodyLayer::MovingStatic
    } else {
        BodyLayer::Static
    };
    let motion = if flags.physical {
        if flags.selected {
            BodyMotion::Kinematic
        } else {
            BodyMotion::Dynamic
        }
    } else if flags.kinematic {
        BodyMotion::Kinematic
    } else {
        BodyMotion::Static
    };
    CreatedBody {
        layer,
        motion,
        sensor: flags.volume_detect,
        start_active: false,
        activation_pending: flags.physical,
    }
}

/// One body handed to [`StepOwner::insert`].
///
/// `half` is half the size on each axis. The owner stores it on the backend.
/// It does not subscribe to script collision events.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlacedBody {
    /// Create-time flags.
    pub flags: FlagBody,
    /// World position, metres.
    pub position: [f32; 3],
    /// Half-extent, metres.
    pub half: [f32; 3],
}

/// Pose, wake and raw contact after a step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StepView {
    /// Native body handle at this observation.
    pub id: u32,
    /// Actor target. A moving support reaches this pose on a later step.
    pub actor_position: [f32; 3],
    /// Actor target orientation, xyzw.
    pub actor_rotation: [f32; 4],
    /// World position.
    pub position: [f32; 3],
    /// Linear velocity.
    pub velocity: [f32; 3],
    /// Angular velocity, radians per second.
    pub angular: [f32; 3],
    /// Body orientation, `(x, y, z, w)`.
    pub rotation: [f32; 4],
    /// Awake after the last wake or step.
    pub awake: bool,
    /// Still waiting for `DrainPendingActivation`.
    pub pending: bool,
    /// Distinct sensor pairs this heartbeat. Script events are not this score.
    pub score: f32,
    /// Script collision callbacks. This owner never subscribes, so this stays 0.
    pub events: u32,
    /// `SubscribedEvents`. Stays false on this row.
    pub subscribed: bool,
    /// Layer after create.
    pub layer: BodyLayer,
    /// Motion after create.
    pub motion: BodyMotion,
}

/// Box or sphere. A resize keeps the kind and rebuilds that shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PrimShape {
    Box,
    Sphere,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ShapeCost {
    pub count: u32,
    /// `_massVolume` (`JoltPrim.cs` 369): the real volume at this size, a
    /// `double` the actor keeps; every use casts it to `float` where Pin9
    /// casts (`OwnVolume` 1320, `ShapeMassFactorOf` 1339-1343).
    pub mass_volume: Option<f64>,
}

impl ShapeCost {
    pub(crate) const SIMPLE: Self = Self {
        count: 1,
        mass_volume: None,
    };
}

impl PrimShape {
    fn install(
        self,
        world: &mut crate::native::FlagWorld,
        id: u32,
        half: [f32; 3],
        physical: bool,
    ) -> Option<ShapeCost> {
        let size = half.map(|x| 2.0 * x);
        match self {
            Self::Box => world.replace_box(id, half).then_some(ShapeCost::SIMPLE),
            Self::Sphere
                if crate::analytic::approx(size[0], size[1])
                    && crate::analytic::approx(size[1], size[2]) =>
            {
                world
                    .replace_sphere(id, half[0])
                    .then_some(ShapeCost::SIMPLE)
            }
            Self::Sphere => world.replace_ellipsoid(id, size, physical),
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Live {
    support: Option<SupportMove>,
    /// `JoltPrim._moveLastClock`: the simulated time of this prim's last set,
    /// and `NEG_INFINITY` before one. A series of plain sets is judged in whole
    /// heartbeats against it (`JoltPrim.Kinematic.cs` 230–258).
    move_clock: f64,
    flags: FlagBody,
    half: [f32; 3],
    /// The prim orientation visible through the actor's getter.
    actor_rotation: [f32; 4],
    /// Native body orientation used for motion and size checks.
    rotation: [f32; 4],
    shape: PrimShape,
    cost: ShapeCost,
    /// `SetBodyDensity`'s recorded mass. 0 before a movable body exists.
    mass: f32,
    /// InWorldz size hold. The physical flag stays set.
    size_held: bool,
    /// Saved by HoldStill on the actor, across native body replacements.
    held_velocity: Option<([f32; 3], [f32; 3])>,
    created: CreatedBody,
    id: u32,
    position: [f32; 3],
    velocity: [f32; 3],
    angular: [f32; 3],
    /// `JoltPrim._velocity`: the velocity the actor carries. The drain writes it
    /// for a body that moves, and `CreateBodyInternal` 573–574 hands it to the
    /// body it makes next. A support the series moves keeps the value it had
    /// before the series, because `ApplyStepState` 682–683 returns at once for a
    /// kinematic body: `velocity` above is the native one, the move that put the
    /// body there.
    actor_velocity: [f32; 3],
    /// `JoltPrim._rotationalVelocity`, for the same reason.
    actor_angular: [f32; 3],
    awake: bool,
    pending: bool,
    score: f32,
    events: u32,
    subscribed: bool,
}

/// One linked part of a root, used by the world-axis size check.
#[derive(Clone, Copy, Debug)]
struct LinkedPart {
    offset: [f32; 3],
    rotation: [f32; 4],
    size: [f32; 3],
}

/// What a size or shape edit did. A refused edit leaves the body as it was.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResizeReply {
    /// The size or shape was written. A non-finite or non-positive size is false.
    pub applied: bool,
    /// Backend id. Unchanged when the edit keeps the body.
    pub id: u32,
    /// Held kinematic by the InWorldz size check. The physical flag can stay set.
    pub held: bool,
    /// `IsPhysical`.
    pub physical: bool,
    /// Motion after the hold or release.
    pub motion: BodyMotion,
    /// Mass read from the body after the edit. The refused edit keeps the old mass.
    pub mass: f32,
    /// Full size on each axis, metres.
    pub size: [f32; 3],
    /// World position.
    pub position: [f32; 3],
    /// Linear velocity.
    pub velocity: [f32; 3],
}

/// Simulator density 1000 times `DensityScaleFactor` (`JoltPrim.cs` 64 and 1311).
const PHYSICAL_DENSITY: f32 = 10.0;

impl Live {
    fn view(self) -> StepView {
        StepView {
            id: self.id,
            // `JoltPrim.Position`'s getter is `_position`: the pose the object was
            // given while the body is kinematic (`NoteKinematicPose` keeps it as
            // `_kinTarget`, `JoltPrim.Kinematic.cs` 172–189), and the body's own
            // place for every other body, which `ApplyStepState` (678–727) drains
            // into `_position` and skips only for a kinematic one. A physical
            // toggle keeps the series while the body is dynamic (137–139, 558), so
            // the two come apart there and the body's place is what the actor
            // reports.
            actor_position: if self.flags.kinematic {
                self.support
                    .map_or(self.position, |move_state| move_state.target)
            } else {
                self.position
            },
            actor_rotation: self.actor_rotation,
            position: self.position,
            velocity: self.velocity,
            angular: self.angular,
            rotation: self.rotation,
            awake: self.awake,
            pending: self.pending,
            score: self.score,
            events: self.events,
            subscribed: self.subscribed,
            layer: self.created.layer,
            motion: self.created.motion,
        }
    }
}

/// The body table refused another insert. `physics.max-bodies` was already full.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TableFull {
    /// The configured cap.
    pub configured: u64,
    /// The count the refused insert would have made.
    pub observed: u64,
}

/// [`StepOwner::insert`] did not store the body.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InsertError {
    /// The configured table is full.
    Full(TableFull),
    /// The backend did not accept the body.
    Backend,
}

/// The bodies this row steps.
///
/// Pose, wake and the sensor score come from the backend. A phantom does not
/// meet a solid unless [`StepOwner::phantom_contact`] is set, which places it
/// on the dynamic layer. A sensor overlap sets the raw score and does not
/// count a script event. A selected body stays kinematic and asleep.
pub struct StepOwner {
    bodies: Vec<Live>,
    /// One controller per stored body, in insert order. Removal drops that slot.
    targets: Vec<Option<crate::target_body::TargetDrive>>,
    world: Option<crate::native::FlagWorld>,
    gravity: [f32; 3],
    damping: f32,
    heartbeat: f32,
    /// `JoltScene._kinematicClock`: the simulated seconds this region has stepped.
    /// A set of a pose is stamped with it, so a series of sets is judged in
    /// simulated time (`JoltScene.cs` 240–247).
    kinematic_clock: f64,
    /// `JoltScene._kinematicHeartbeat`: the time the last heartbeat covered.
    kinematic_heartbeat: f32,
    /// `JoltScene._stepCount` counts the heartbeats that took a step, and
    /// `IsRegionLoading` is `_stepCount == 0` (`JoltScene.cs` 221): a region that
    /// has not stepped yet takes no set of a pose to be a motion.
    stepped: bool,
    collision_steps: u32,
    max_bodies: u32,
    /// Overlap with a volume detector sets [`StepView::score`]. Off, the score stays 0.
    pub sensor_detection: bool,
    /// A phantom resolves against a solid the way a solid does.
    pub phantom_contact: bool,
    /// `BasicForcesBehaviour` is InWorldz, so [`StepOwner::set_size`] may hold the body.
    pub inworldz_sizes: bool,
    pub(crate) jolt: crate::JoltConfig,
    links: Vec<Vec<LinkedPart>>,
}

impl StepOwner {
    /// Gravity is metres per second squared. `heartbeat` is one rate-0 simulate.
    /// `collision_steps` slices that simulate inside the backend: the value
    /// `JoltConfig.CollisionStepsAt` gives the effective rate, which the loader
    /// clamps to 1..=64 and production builds this owner only from, as one
    /// backend step gives every body the same count. Jolt's Update
    /// segfaults on a huge sub-step count (fuzz finding F111), so
    /// [`StepOwner::simulate`] traps an out-of-range value in debug builds.
    /// `max_bodies` is the configured table size.
    #[must_use]
    pub fn new(
        gravity: [f32; 3],
        damping: f32,
        heartbeat: f32,
        collision_steps: u32,
        max_bodies: u32,
    ) -> Self {
        Self {
            bodies: Vec::new(),
            targets: Vec::new(),
            world: None,
            gravity,
            damping,
            heartbeat,
            kinematic_clock: 0.0,
            // JoltScene.cs 245 starts the heartbeat at the default rate's length.
            kinematic_heartbeat: 1.0 / 11.0,
            stepped: false,
            collision_steps,
            max_bodies: max_bodies.max(1),
            sensor_detection: true,
            phantom_contact: false,
            inworldz_sizes: true,
            jolt: crate::JoltConfig::default(),
            links: Vec::new(),
        }
    }

    /// How many bodies this table will hold.
    #[must_use]
    pub fn max_bodies(&self) -> u32 {
        self.max_bodies
    }

    /// How many bodies are stored.
    #[must_use]
    pub fn len(&self) -> usize {
        self.bodies.len()
    }

    /// No body is stored.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.bodies.is_empty()
    }

    /// Insert one asleep body and return its create-time view.
    ///
    /// A table that is already full returns [`TableFull`] and stores nothing.
    pub fn insert(&mut self, placed: PlacedBody) -> Result<StepView, InsertError> {
        let next = u64::try_from(self.bodies.len().saturating_add(1)).unwrap_or(u64::MAX);
        let cap = usize::try_from(self.max_bodies).unwrap_or(usize::MAX);
        if self.bodies.len() >= cap {
            return Err(InsertError::Full(TableFull {
                configured: u64::from(self.max_bodies),
                observed: next,
            }));
        }
        let created = create_body(placed.flags);
        let (id, mass, cost) = self.add_backend(
            &placed,
            created,
            [0.0; 3],
            [0.0; 3],
            [0.0, 0.0, 0.0, 1.0],
            PrimShape::Box,
        );
        if id == crate::native::INVALID_BODY {
            return Err(InsertError::Backend);
        }
        if let Some(world) = self.world.as_mut() {
            world.watch_contact(id, false);
        }
        let body = Live {
            support: None,
            move_clock: f64::NEG_INFINITY,
            flags: placed.flags,
            half: placed.half,
            shape: PrimShape::Box,
            cost,
            mass,
            size_held: false,
            held_velocity: None,
            created,
            id,
            position: placed.position,
            velocity: [0.0; 3],
            angular: [0.0; 3],
            actor_velocity: [0.0; 3],
            actor_angular: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
            actor_rotation: [0.0, 0.0, 0.0, 1.0],
            awake: false,
            pending: created.activation_pending,
            score: 0.0,
            events: 0,
            subscribed: false,
        };
        let view = body.view();
        self.bodies.push(body);
        self.targets.push(None);
        self.links.push(Vec::new());
        Ok(view)
    }

    /// Drops the most recently stored body and frees its backend slot.
    ///
    /// The controller for that slot goes with it. A body stored afterwards
    /// does not inherit the move.
    pub fn remove_last(&mut self) -> bool {
        let Some(body) = self.bodies.pop() else {
            return false;
        };
        self.targets.pop();
        self.links.pop();
        if let Some(world) = self.world.as_mut() {
            world.remove(body.id);
        }
        true
    }

    /// True when any stored body has a controller.
    #[must_use]
    pub(crate) fn has_target(&self) -> bool {
        self.targets.iter().any(Option::is_some)
    }

    /// Attach a controller to one stored body.
    ///
    /// A missing index or a non-finite setting leaves the existing controller in place.
    pub(crate) fn arm_at(
        &mut self,
        index: usize,
        settings: crate::target_body::TargetSettings,
    ) -> bool {
        if !crate::target_body::settings_admitted(&settings) {
            return false;
        }
        let Some(slot) = self.targets.get_mut(index) else {
            return false;
        };
        *slot = Some(crate::target_body::TargetDrive::new(settings));
        true
    }

    /// Store one script request on the body that was armed.
    ///
    /// False means that body has no controller, or the request was not finite.
    /// A spin grab also writes that angular velocity on this body.
    pub(crate) fn command_at(
        &mut self,
        index: usize,
        command: crate::target_body::TargetCommand,
    ) -> bool {
        let Some(drive) = self.targets.get_mut(index).and_then(Option::as_mut) else {
            return false;
        };
        let spin = match &command {
            crate::target_body::TargetCommand::SpinGrab { angular } => Some(*angular),
            _ => None,
        };
        let applied = drive.apply(command);
        if applied && let Some(angular) = spin {
            let _ = self.set_angular_velocity(index, angular);
        }
        applied
    }

    /// The controller's plan after the last heartbeat. A missing controller is idle.
    #[must_use]
    pub(crate) fn target_flags_at(&self, index: usize) -> crate::target_body::TargetFlags {
        match self.targets.get(index).and_then(Option::as_ref) {
            Some(drive) => drive.flags(),
            None => crate::target_body::TargetFlags {
                move_on: false,
                hover: false,
                grab: false,
                inworldz: true,
            },
        }
    }

    /// Publish the pairs gathered across one heartbeat.
    pub(crate) fn publish_scores(&mut self, pairs: &std::collections::BTreeSet<(usize, usize)>) {
        self.apply_pair_scores(pairs);
    }

    /// One rate-0 simulate: drain activation, then one backend step of `heartbeat`.
    pub fn heartbeat(&mut self) {
        self.simulate(1, self.heartbeat);
    }

    /// One heartbeat that took a step, on the path that steps the scene through
    /// [`StepOwner::drive_scene`] rather than [`StepOwner::simulate`].
    pub(crate) fn mark_stepped(&mut self) {
        self.stepped = true;
    }

    /// Drain pending activation, then call the backend `steps` times.
    ///
    /// Zero steps leave every position where it was. Each step uses
    /// `step_seconds` and the configured collision-step count.
    pub fn simulate(&mut self, steps: i32, step_seconds: f32) {
        self.drain_activation();
        if steps <= 0 || !step_seconds.is_finite() || step_seconds <= 0.0 {
            return;
        }
        self.stepped = true;
        self.step_supports(step_seconds * steps as f32);
        // The configured collision-step count is clamped to 1..=64 in
        // jolt_config.rs, and Jolt's Update segfaults on a huge sub-step
        // count (fuzz finding F111). Trap an out-of-range value here instead
        // of handing the i32::MAX fallback below to the backend.
        debug_assert!(
            self.collision_steps <= 64,
            "collision_steps {} outside the configured 1..=64 range (F111)",
            self.collision_steps
        );
        let slices = i32::try_from(self.collision_steps).unwrap_or(i32::MAX);
        let mut pairs = std::collections::BTreeSet::new();
        for _ in 0..steps {
            let reports = if let Some(world) = self.world.as_mut() {
                let _ = world.step(step_seconds, slices);
                world.drain_contacts()
            } else {
                Vec::new()
            };
            if self.sensor_detection {
                self.collect_reports(&reports, &mut pairs);
            }
        }
        self.read_poses(true);
        self.apply_pair_scores(&pairs);
    }

    /// Views in insert order.
    #[must_use]
    pub fn views(&self) -> Vec<StepView> {
        self.bodies.iter().copied().map(Live::view).collect()
    }

    /// Sample the native transforms between steps. The actor targets, velocities and
    /// awake flags still describe the latest actor update, as in the Pin9 recorder.
    pub(crate) fn observed_views(&self) -> Vec<StepView> {
        let mut views = self.views();
        if let Some(world) = &self.world {
            for view in &mut views {
                let pose = world.pose(view.id);
                view.position = pose.position;
                view.rotation = pose.rotation;
            }
        }
        views
    }

    /// Drain pending activation and read the pose before a target heartbeat.
    pub fn begin_target_step(&mut self) {
        self.drain_activation();
        self.read_poses(false);
    }

    /// Read the pose back from the backend.
    pub fn refresh_poses(&mut self) {
        self.read_poses(false);
    }

    /// One solver slice of `dt` seconds, then the pose.
    pub fn integrate_slice(&mut self, dt: f32) {
        if let Some(world) = self.world.as_mut() {
            let _ = world.step(dt, 1);
        }
        self.read_poses(true);
    }

    /// The gravity factor stored on this body.
    #[must_use]
    pub fn gravity_factor(&self, index: usize) -> Option<f32> {
        let id = self.bodies.get(index)?.id;
        self.world.as_ref().map(|world| world.gravity_factor(id))
    }

    /// Replace one body's linear velocity. The index must already be stored.
    pub fn set_linear_velocity(&mut self, index: usize, velocity: [f32; 3]) -> bool {
        let Some(id) = self.bodies.get(index).map(|body| body.id) else {
            return false;
        };
        let wrote = match self.world.as_mut() {
            Some(world) => world.set_linear_velocity(id, velocity),
            None => false,
        };
        if let Some(body) = self.bodies.get_mut(index) {
            // `JoltPrim.Velocity` 1571–1592 caches the value on the actor whatever
            // the body's kind and pushes it to a physical one, and
            // `CreateBodyInternal` 573 hands that cache to the next body it makes.
            body.actor_velocity = velocity;
            if wrote {
                body.velocity = velocity;
            }
        }
        wrote
    }

    /// Replace one body's angular velocity. The index must already be stored.
    pub fn set_angular_velocity(&mut self, index: usize, angular: [f32; 3]) -> bool {
        let Some(id) = self.bodies.get(index).map(|body| body.id) else {
            return false;
        };
        let wrote = match self.world.as_mut() {
            Some(world) => world.set_angular_velocity(id, angular),
            None => false,
        };
        if let Some(body) = self.bodies.get_mut(index) {
            // `JoltPrim.RotationalVelocity` 1594–1604, cached as `CreateBodyInternal`
            // 574 hands it on.
            body.actor_angular = angular;
            if wrote {
                body.angular = angular;
            }
        }
        wrote
    }

    /// Replace one body's orientation. The index must already be stored.
    ///
    /// The id stays. A non-finite component is refused. Pin9's physical toggle
    /// copies this orientation into the replacement (`JoltPrim.cs` 572).
    pub fn set_orientation(&mut self, index: usize, rotation: [f32; 4]) -> bool {
        let Some(unit) = crate::native::unit_body_rotation(rotation) else {
            return false;
        };
        let Some(id) = self.bodies.get(index).map(|body| body.id) else {
            return false;
        };
        let wrote = match self.world.as_mut() {
            Some(world) => world.set_rotation(id, unit),
            None => false,
        };
        if wrote && let Some(body) = self.bodies.get_mut(index) {
            body.rotation = unit;
            body.actor_rotation = rotation;
        }
        wrote
    }

    /// Backend orientation and angular velocity. `None` when the index or the id is missing.
    ///
    /// This is `GetRotation` and `GetAngularVelocity`, not the cached actor values.
    #[must_use]
    pub fn backend_spin(&self, index: usize) -> Option<([f32; 4], [f32; 3])> {
        let id = self.bodies.get(index)?.id;
        if id == crate::native::INVALID_BODY {
            return None;
        }
        self.world.as_ref().map(|world| {
            let pose = world.pose(id);
            (pose.rotation, pose.angular)
        })
    }

    /// Replace one body's gravity factor.
    pub fn set_gravity_factor(&mut self, index: usize, factor: f32) -> bool {
        let Some(id) = self.bodies.get(index).map(|body| body.id) else {
            return false;
        };
        match self.world.as_mut() {
            Some(world) => world.set_gravity_factor(id, factor),
            None => false,
        }
    }

    /// Wake one stored body.
    pub fn activate_stored(&mut self, index: usize) -> bool {
        let Some(id) = self.bodies.get(index).map(|body| body.id) else {
            return false;
        };
        if let Some(world) = self.world.as_mut() {
            world.activate(id);
            true
        } else {
            false
        }
    }

    /// One stored view. `None` when `index` is past the table.
    #[must_use]
    pub(crate) fn view(&self, index: usize) -> Option<StepView> {
        self.bodies.get(index).copied().map(Live::view)
    }

    /// The backend id of one stored body.
    #[must_use]
    pub fn handle(&self, index: usize) -> Option<u32> {
        self.bodies.get(index).map(|body| body.id)
    }

    /// The flags last written on this body.
    #[must_use]
    pub fn flag_body(&self, index: usize) -> Option<FlagBody> {
        self.bodies.get(index).map(|body| body.flags)
    }

    /// `IsPhysical`. A change removes the body and creates another where the
    /// object is, carrying linear velocity, angular velocity and orientation
    /// (`JoltPrim.cs` 569–575, 1196–1221). The same value keeps the id.
    ///
    /// A series of plain sets survives the toggle. `RecreateBody` reaches
    /// `CreateBodyInternal`, which recomputes `_kinematicBody` from
    /// `KinematicWanted` (`JoltPrim.cs` 558, `JoltPrim.Kinematic.cs` 137–139) and
    /// resets only the waiting pose, the glide and the moved flag (560–567):
    /// `_moveKinematic`, its gap and its speed window are left alone, and their
    /// writers are the hint setter, `NoteMoveSet` and `EndMove`
    /// (`JoltPrim.Kinematic.cs` 112, 250, 254, 354). A prim toggled physical
    /// mid-series is therefore a dynamic body with the series kept, and toggled
    /// back it is a kinematic one again on the strength of that series, which the
    /// next heartbeat ends through `EndMove` once the quiet time is over. The
    /// body is never left kinematic with no move to follow.
    pub fn set_physical(&mut self, index: usize, physical: bool) -> ResizeReply {
        let Some(current) = self.bodies.get(index).copied() else {
            return self.missing_resize();
        };
        if current.flags.physical == physical {
            return self
                .reply_at(index, current.id != crate::native::INVALID_BODY)
                .unwrap_or_else(|| self.missing_resize());
        }
        let series = current.support.is_some_and(|move_state| move_state.series);
        let mut flags = current.flags;
        flags.physical = physical;
        flags.kinematic = self.kinematic_wanted(&flags, series);
        // `CreateBodyInternal` 571–574 puts the new body where the object is, with
        // the velocity the actor carries, and 604–612 makes a kinematic one at
        // rest because only `StepKinematic` moves it. The actor's place is what
        // `Live::view` reports: the pose a series last set while the body is
        // kinematic, and the body's own place otherwise.
        let actor = current.view();
        let at_rest = flags.kinematic;
        let placed = Live {
            position: actor.actor_position,
            velocity: if at_rest {
                [0.0; 3]
            } else {
                current.actor_velocity
            },
            angular: if at_rest {
                [0.0; 3]
            } else {
                current.actor_angular
            },
            ..current
        };
        // 564–565 re-points the waiting pose at the object; the series, its gap
        // and its speed window survive.
        let turned =
            crate::native::unit_body_rotation(actor.actor_rotation).unwrap_or(current.rotation);
        let kept = current
            .support
            .map(|move_state| move_state.recreated(placed.position, turned));
        let changed = self.recreate(index, placed, flags);
        if let Some(body) = self.bodies.get_mut(index) {
            body.support = kept;
        }
        self.reply_at(index, changed)
            .unwrap_or_else(|| self.missing_resize())
    }

    /// `KinematicWanted` (`JoltPrim.Kinematic.cs` 137–139), which
    /// `CreateBodyInternal` 558 reads on every create rather than keeping the
    /// flag it had. Ferroan has no producer of the keyframed hint, so the series
    /// is the only term that can be true here, and the `_linkRoot == null` term
    /// has no counterpart: a welded child is not a body of this owner's to make.
    fn kinematic_wanted(&self, flags: &FlagBody, series: bool) -> bool {
        series
            && !flags.physical
            && !flags.phantom
            && !flags.volume_detect
            && self.jolt.moved_prims_carry_riders
    }

    fn recreate(&mut self, index: usize, current: Live, flags: FlagBody) -> bool {
        let created = create_body(flags);
        if let Some(world) = self.world.as_mut() {
            world.remove(current.id);
        }
        let (id, mass, cost) = self.add_backend(
            &PlacedBody {
                flags,
                position: current.position,
                half: current.half,
            },
            created,
            current.velocity,
            current.angular,
            current.rotation,
            current.shape,
        );
        let Some(body) = self.bodies.get_mut(index) else {
            return false;
        };
        body.support = None;
        body.flags = flags;
        body.created = created;
        body.id = id;
        body.cost = cost;
        body.mass = mass;
        body.position = current.position;
        body.velocity = current.velocity;
        body.angular = current.angular;
        body.rotation = current.rotation;
        body.awake = false;
        body.pending = created.activation_pending;
        body.score = 0.0;
        self.apply_size_hold(index);
        id != crate::native::INVALID_BODY
    }

    /// `Phantom`. The body id stays. The layer is applied in place.
    pub fn set_phantom(&mut self, index: usize, phantom: bool) -> bool {
        self.retarget_layer(index, |flags| flags.phantom = phantom)
    }

    /// `SetVolumeDetect`. Non-zero is on. The body id stays and volume detect wins.
    pub fn set_volume_detect(&mut self, index: usize, param: i32) -> bool {
        self.retarget_layer(index, |flags| flags.volume_detect = param != 0)
    }

    /// The backend sensor bit on this body. `None` when the index or the id is missing.
    #[must_use]
    pub fn backend_sensor(&self, index: usize) -> Option<bool> {
        let id = self.bodies.get(index)?.id;
        if id == crate::native::INVALID_BODY {
            return None;
        }
        self.world.as_ref().map(|world| world.is_sensor(id))
    }

    /// `Size`. A non-finite or non-positive component is refused and the body stays.
    ///
    /// A finite change rebuilds the shape on the same id, writes the mass from
    /// that shape, then applies the InWorldz size hold to the link root.
    pub fn set_size(&mut self, index: usize, size: [f32; 3]) -> ResizeReply {
        let Some(current) = self.reply_at(index, false) else {
            return self.missing_resize();
        };
        // `JoltPrim.Size`'s guard (`JoltPrim.cs` 1146, `NonFiniteGuard.OkSize`
        // at `NonFiniteGuard.cs` 52-53): a size that is not finite and
        // strictly positive leaves the body as it was. The reply the caller
        // gets back is the unchanged one and says nothing about why, so the
        // refusal is reported (`physics.prim-finite`) as Pin9 logs it.
        let failed = crate::native::unusable_floats(&size, true);
        if failed > 0 {
            crate::native::report_prim_finite(
                size.len() as u64,
                failed as u64,
                crate::native::ROUTE_BODY_EDIT,
            );
            return current;
        }
        let half = [size[0] * 0.5, size[1] * 0.5, size[2] * 0.5];
        let shape = self.bodies[index].shape;
        if half == self.bodies[index].half {
            return self.reply_at(index, true).unwrap_or(current);
        }
        self.reshape(index, shape, half, current)
    }

    /// Apply the uncut sphere profile at the current size.
    pub fn set_sphere(&mut self, index: usize) -> ResizeReply {
        let Some(current) = self.reply_at(index, false) else {
            return self.missing_resize();
        };
        self.reshape(index, PrimShape::Sphere, self.bodies[index].half, current)
    }

    fn reshape(
        &mut self,
        index: usize,
        shape: PrimShape,
        half: [f32; 3],
        current: ResizeReply,
    ) -> ResizeReply {
        let body = self.bodies[index];
        let Some(world) = self.world.as_mut() else {
            return current;
        };
        let Some(cost) = shape.install(world, body.id, half, body.flags.physical) else {
            return current;
        };
        let mass = world
            .apply_density(body.id, PHYSICAL_DENSITY, cost.mass_volume)
            .unwrap_or(0.0);
        let body = &mut self.bodies[index];
        body.half = half;
        body.shape = shape;
        body.cost = cost;
        body.mass = mass;
        self.apply_size_hold(index);
        self.reply_at(index, true).unwrap_or(current)
    }

    /// Records a child of `root` for `CheckPhysicalSize`. The child has no body of its own.
    pub fn link_part(
        &mut self,
        root: usize,
        position: [f32; 3],
        rotation: [f32; 4],
        size: [f32; 3],
    ) -> ResizeReply {
        let Some(current) = self.reply_at(root, false) else {
            return self.missing_resize();
        };
        // The linked part's pose, rotation and size on the pin's rule: the
        // position and the orientation by `NonFiniteGuard.Ok` (`JoltPrim.cs`
        // 1051 and 1071) and the size by `OkSize` (1146). A refusal leaves the
        // root as it was and is reported, as `NonFiniteGuard.Rejected` reports
        // it in Pin9, because the unchanged reply says nothing about why.
        let failed = crate::native::unusable_floats(&position, false)
            + crate::native::unusable_floats(&rotation, false)
            + crate::native::unusable_floats(&size, true);
        if failed > 0 {
            crate::native::report_prim_finite(
                (position.len() + rotation.len() + size.len()) as u64,
                failed as u64,
                crate::native::ROUTE_BODY_EDIT,
            );
            return current;
        }
        let count = self.links[root].len() as u64 + 2;
        if count > ferroan_diag::MAX_LINKSET_PRIMS {
            ferroan_diag::refuse(
                ferroan_diag::REGION_LINKSET_PRIMS,
                ferroan_diag::Kind::Hard,
                ferroan_diag::MAX_LINKSET_PRIMS,
                count,
                "physics.link-part",
            );
            return current;
        }
        let body = self.bodies[root];
        let Some(q) = unit_rotation(body.rotation) else {
            return current;
        };
        let Some(child_rotation) = unit_rotation(rotation) else {
            return current;
        };
        let inverse = [-q[0], -q[1], -q[2], q[3]];
        let delta = std::array::from_fn(|i| position[i] - body.position[i]);
        self.links[root].push(LinkedPart {
            offset: crate::physical_limits::transform(delta, inverse),
            rotation: crate::physical_limits::quaternion_mul(inverse, child_rotation),
            size,
        });
        self.apply_size_hold(root);
        self.reply_at(root, true).unwrap_or(current)
    }

    /// Resizes one linked child and runs the root's size check again.
    pub fn set_linked_size(&mut self, root: usize, part: usize, size: [f32; 3]) -> ResizeReply {
        let Some(current) = self.reply_at(root, false) else {
            return self.missing_resize();
        };
        // As [`Self::set_size`]: the linked child's size on the same rule.
        let failed = crate::native::unusable_floats(&size, true);
        if failed > 0 {
            crate::native::report_prim_finite(
                size.len() as u64,
                failed as u64,
                crate::native::ROUTE_BODY_EDIT,
            );
            return current;
        }
        let Some(child) = self.links[root].get_mut(part) else {
            return current;
        };
        child.size = size;
        self.apply_size_hold(root);
        self.reply_at(root, true).unwrap_or(current)
    }

    /// Collision shapes contributed by this actor, including the cells of an ellipsoid.
    #[must_use]
    pub fn shape_count(&self, index: usize) -> Option<f32> {
        self.bodies.get(index).map(|body| body.cost.count as f32)
    }

    fn missing_resize(&self) -> ResizeReply {
        ResizeReply {
            applied: false,
            id: crate::native::INVALID_BODY,
            held: false,
            physical: false,
            motion: BodyMotion::Static,
            mass: 0.0,
            size: [0.0; 3],
            position: [0.0; 3],
            velocity: [0.0; 3],
        }
    }

    fn reply_at(&self, index: usize, applied: bool) -> Option<ResizeReply> {
        let body = self.bodies.get(index)?;
        Some(ResizeReply {
            applied,
            id: body.id,
            held: body.size_held,
            physical: body.flags.physical,
            motion: body.created.motion,
            mass: body.mass,
            size: [body.half[0] * 2.0, body.half[1] * 2.0, body.half[2] * 2.0],
            position: body.position,
            velocity: body.velocity,
        })
    }

    fn link_root_of(&self, index: usize) -> usize {
        index
    }

    fn apply_size_hold(&mut self, root: usize) {
        let held = self.extent_refused(root);
        let Some(body) = self.bodies.get_mut(root) else {
            return;
        };
        body.size_held = held;
        self.update_hold(root);
    }

    fn update_hold(&mut self, root: usize) {
        let body = self.bodies[root];
        if !body.flags.physical {
            return;
        }
        let held = body.flags.selected || body.held_velocity.is_some() || body.size_held;
        if held == (body.created.motion == BodyMotion::Kinematic) {
            return;
        }
        let id = body.id;
        if !self
            .world
            .as_mut()
            .is_some_and(|world| world.set_kept_still(id, held))
        {
            return;
        }
        let mass = if held {
            None
        } else {
            self.world
                .as_mut()
                .and_then(|world| world.apply_density(id, PHYSICAL_DENSITY, body.cost.mass_volume))
        };
        let Some(body) = self.bodies.get_mut(root) else {
            return;
        };
        body.angular = [0.0; 3];
        body.created.motion = if held {
            BodyMotion::Kinematic
        } else {
            BodyMotion::Dynamic
        };
        body.velocity = [0.0; 3];
        // `HoldSelected` 1968–1977 stops the body and zeroes the velocity the actor
        // carries, which `CreateBodyInternal` 573–574 hands to the next body it
        // makes. `HoldStill` 1898–1907 saved it first, and `ReleaseHold` 1949–1964
        // puts the saved pair back.
        body.actor_velocity = [0.0; 3];
        body.actor_angular = [0.0; 3];
        body.awake = !held;
        body.pending = false;
        if let Some(mass) = mass {
            body.mass = mass;
        }
    }

    /// Pin9 HoldStill / ReleaseHold without elapsed-time interpolation.
    pub(crate) fn set_held(&mut self, index: usize, held: bool) -> ResizeReply {
        let Some(body) = self.bodies.get_mut(index) else {
            return self.missing_resize();
        };
        if held {
            if body.flags.physical && body.held_velocity.is_none() {
                body.held_velocity = Some((body.velocity, body.angular));
                self.update_hold(index);
            }
        } else if let Some((linear, angular)) = body.held_velocity.take() {
            let resume = body.flags.physical && !body.flags.selected && !body.size_held;
            self.update_hold(index);
            if resume {
                self.set_linear_velocity(index, linear);
                self.set_angular_velocity(index, angular);
            }
        }
        self.reply_at(index, true)
            .unwrap_or_else(|| self.missing_resize())
    }

    fn extent_refused(&self, root: usize) -> bool {
        if !self.inworldz_sizes {
            return false;
        }
        let Some(body) = self.bodies.get(root) else {
            return false;
        };
        if !body.flags.physical {
            return false;
        }
        let mut min = [f32::INFINITY; 3];
        let mut max = [f32::NEG_INFINITY; 3];
        let Some(q) = unit_rotation(body.rotation) else {
            return true;
        };
        crate::physical_limits::include_part(
            body.position,
            q,
            [body.half[0] * 2.0, body.half[1] * 2.0, body.half[2] * 2.0],
            &mut min,
            &mut max,
        );
        for part in &self.links[root] {
            let offset = crate::physical_limits::transform(part.offset, q);
            let rotation = crate::physical_limits::quaternion_mul(q, part.rotation);
            crate::physical_limits::include_part(
                std::array::from_fn(|i| body.position[i] + offset[i]),
                unit_rotation(rotation).unwrap_or(q),
                part.size,
                &mut min,
                &mut max,
            );
        }
        let extent = [max[0] - min[0], max[1] - min[1], max[2] - min[2]];
        crate::physical_limits::check_extent(extent[0], extent[1], extent[2])
            != crate::physical_limits::PhysicalVerdict::Ok
    }

    fn retarget_layer(&mut self, index: usize, change: impl FnOnce(&mut FlagBody)) -> bool {
        let Some(current) = self.bodies.get(index).copied() else {
            return false;
        };
        if current.id == crate::native::INVALID_BODY {
            return false;
        }
        let mut flags = current.flags;
        change(&mut flags);
        if flags == current.flags {
            return true;
        }
        let created = create_body(flags);
        let layer = object_layer(created, self.phantom_contact);
        let wrote = match self.world.as_mut() {
            Some(world) => {
                world.set_object_layer(current.id, layer)
                    && world.set_sensor(current.id, created.sensor)
            }
            None => false,
        };
        if !wrote {
            return false;
        }
        let Some(body) = self.bodies.get_mut(index) else {
            return false;
        };
        body.flags = flags;
        body.created = created;
        if flags.physical {
            body.pending = true;
        }
        true
    }

    fn add_backend(
        &mut self,
        placed: &PlacedBody,
        created: CreatedBody,
        velocity: [f32; 3],
        angular: [f32; 3],
        rotation: [f32; 4],
        shape: PrimShape,
    ) -> (u32, f32, ShapeCost) {
        if self.world.is_none() {
            let opened =
                crate::native::FlagWorld::open(self.max_bodies, self.gravity[2], &self.jolt);
            match opened {
                Ok(mut world) => {
                    world.two_sided_meshes = self.jolt.two_sided_mesh_collision;
                    self.world = Some(world);
                }
                Err(_) => return (crate::native::INVALID_BODY, 0.0, ShapeCost::SIMPLE),
            }
        }
        let layer = object_layer(created, self.phantom_contact);
        let motion = match created.motion {
            BodyMotion::Kinematic => 1,
            BodyMotion::Dynamic => 2,
            BodyMotion::Static => 0,
        };
        let desc = crate::native::BoxBody {
            half: placed.half,
            position: placed.position,
            motion,
            layer,
            sensor: created.sensor,
            damping: self.damping,
            velocity,
            angular,
            rotation,
        };
        let Some(world) = self.world.as_mut() else {
            return (crate::native::INVALID_BODY, 0.0, ShapeCost::SIMPLE);
        };
        let id = world.add_box(&desc);
        if id == crate::native::INVALID_BODY {
            return (id, 0.0, ShapeCost::SIMPLE);
        }
        let cost = match shape {
            PrimShape::Box => ShapeCost::SIMPLE,
            PrimShape::Sphere => match shape.install(world, id, placed.half, placed.flags.physical)
            {
                Some(cost) => cost,
                None => {
                    world.remove(id);
                    return (crate::native::INVALID_BODY, 0.0, ShapeCost::SIMPLE);
                }
            },
        };
        let mass = if motion == 0 {
            0.0
        } else {
            world
                .apply_density(id, PHYSICAL_DENSITY, cost.mass_volume)
                .unwrap_or(0.0)
        };
        (id, mass, cost)
    }

    fn drain_activation(&mut self) {
        let ids: Vec<u32> = self
            .bodies
            .iter_mut()
            .filter_map(|body| {
                if !body.pending {
                    return None;
                }
                let wake = activate_pending(body.created);
                body.pending = wake.pending;
                body.awake = wake.awake;
                if wake.awake { Some(body.id) } else { None }
            })
            .collect();
        if let Some(world) = self.world.as_mut() {
            for id in ids {
                world.activate(id);
            }
        }
    }

    fn read_poses(&mut self, after_step: bool) {
        let poses: Vec<crate::native::BodyPose> = {
            let Some(world) = self.world.as_ref() else {
                return;
            };
            self.bodies.iter().map(|body| world.pose(body.id)).collect()
        };
        for (body, pose) in self.bodies.iter_mut().zip(poses) {
            body.position = pose.position;
            // Pin9 drains active dynamic bodies and their final sleep update.
            // A kinematic support keeps the orientation supplied by its actor.
            // A translation-only step leaves even a non-unit prim rotation intact.
            if after_step
                && body.created.motion == BodyMotion::Dynamic
                && (pose.active || body.awake)
                && body.rotation != pose.rotation
            {
                body.actor_rotation = pose.rotation;
            }
            body.rotation = pose.rotation;
            // A static body has no motion properties. Pin9 keeps the actor's
            // last drained velocity across that recreate (`JoltPrim.Velocity`
            // and `JoltPrim.RotationalVelocity`). A kinematic body does have
            // them: Jolt keeps the velocity of the move that put it there, and
            // `fixtures/jolt-record/keyframed.txt` records that velocity on
            // every beat of a series of plain sets.
            if body.created.motion == BodyMotion::Dynamic || body.flags.kinematic {
                body.velocity = pose.velocity;
                body.angular = pose.angular;
            }
            if after_step && body.created.motion == BodyMotion::Dynamic {
                // The drain writes the actor's cached velocity for a body that
                // moves, and `CreateBodyInternal` 573–574 hands it to the next
                // body it makes. The block above also stores the native velocity
                // of a kinematic support, which the drain never does: 682–683
                // returns at once for a kinematic body, so a prim a series has
                // been moving carries the velocity it had before the series.
                body.actor_velocity = pose.velocity;
                body.actor_angular = pose.angular;
            }
            body.awake = pose.active;
        }
    }

    /// One backend step while at least one body has a controller.
    ///
    /// Each controller writes only its own body. An armed controller is a step
    /// listener, as `BasicForcesStepProvider.OnStep` is, so Jolt tests sleep
    /// only on the last slice. An unarmed controller keeps one update per
    /// slice and no listener. Contact reports are added to `pairs` and are
    /// not published here: the heartbeat publishes once.
    pub(crate) fn drive_scene(
        &mut self,
        duration: f32,
        pairs: &mut std::collections::BTreeSet<(usize, usize)>,
    ) {
        if self.bodies.is_empty() || !duration.is_finite() || duration <= 0.0 {
            let steps = if duration.is_finite() && duration > 0.0 {
                1
            } else {
                0
            };
            self.simulate(steps, duration);
            return;
        }
        self.begin_target_step();
        let mut drives = std::mem::take(&mut self.targets);
        for (index, slot) in drives.iter_mut().enumerate() {
            let Some(drive) = slot else {
                continue;
            };
            let Some(pose) = self
                .bodies
                .get(index)
                .map(|body| crate::target_body::TargetPose {
                    position: body.position,
                    velocity: body.velocity,
                    angular: body.angular,
                    awake: body.awake,
                })
            else {
                continue;
            };
            let prepared = drive.prepare(pose);
            let _ = self.apply_target_write(index, prepared);
        }
        self.refresh_poses();
        let slices = self.collision_steps.max(1);
        let slice = duration / slices as f32;
        let armed = drives
            .iter()
            .any(|slot| slot.as_ref().is_some_and(|drive| drive.armed()));
        if armed {
            let ids: Vec<(usize, u32)> = self
                .bodies
                .iter()
                .enumerate()
                .map(|(index, body)| (index, body.id))
                .collect();
            if let Some(world) = self.world.as_mut() {
                let steps = i32::try_from(slices).unwrap_or(i32::MAX);
                let _ = world.step_with_listener(duration, steps, |step_seconds, access| {
                    for &(index, id) in &ids {
                        let Some(drive) = drives.get_mut(index).and_then(Option::as_mut) else {
                            continue;
                        };
                        let pose = access.pose(id);
                        if !pose.active || !drive.armed() {
                            continue;
                        }
                        let written = drive.on_slice(
                            crate::target_body::TargetPose {
                                position: pose.position,
                                velocity: pose.velocity,
                                angular: pose.angular,
                                awake: true,
                            },
                            step_seconds,
                        );
                        if let Some(velocity) = written.velocity {
                            let _ = access.set_linear_velocity(id, velocity);
                        }
                        if let Some(angular) = written.angular {
                            let _ = access.set_angular_velocity(id, angular);
                        }
                        if let Some(factor) = written.gravity {
                            let _ = access.set_gravity_factor(id, factor);
                        }
                    }
                });
            }
            self.note_reports(pairs);
            self.read_poses(true);
        } else {
            for _ in 0..slices {
                self.integrate_slice(slice);
                self.note_reports(pairs);
            }
        }
        self.targets = drives;
    }

    /// Contact reports from the update that just returned, kept for the heartbeat.
    fn note_reports(&mut self, pairs: &mut std::collections::BTreeSet<(usize, usize)>) {
        if !self.sensor_detection {
            return;
        }
        let Some(world) = self.world.as_mut() else {
            return;
        };
        let reports = world.drain_contacts();
        self.collect_reports(&reports, pairs);
    }

    fn apply_target_write(&mut self, index: usize, write: crate::target_body::TargetWrite) -> bool {
        if let Some(factor) = write.gravity
            && !self.set_gravity_factor(index, factor)
        {
            return false;
        }
        if let Some(velocity) = write.velocity
            && !self.set_linear_velocity(index, velocity)
        {
            return false;
        }
        if let Some(angular) = write.angular
            && !self.set_angular_velocity(index, angular)
        {
            return false;
        }
        !write.wake || self.activate_stored(index)
    }

    /// Distinct pairs named by this step's reports.
    ///
    /// An ended report is skipped. A continuing report is skipped unless one
    /// body wants events. A pair already counted in an earlier step of this
    /// heartbeat stays one score.
    fn collect_reports(
        &self,
        reports: &[crate::native::ReportedContact],
        pairs: &mut std::collections::BTreeSet<(usize, usize)>,
    ) {
        for report in reports {
            let (a, b, persist) = match *report {
                crate::native::ReportedContact::End { .. } => continue,
                crate::native::ReportedContact::Persist { a, b } => (a, b, true),
                crate::native::ReportedContact::Begin { a, b } => (a, b, false),
            };
            if persist && !self.wants_events(a) && !self.wants_events(b) {
                continue;
            }
            let Some(i) = self.index_of(a) else {
                continue;
            };
            let Some(j) = self.index_of(b) else {
                continue;
            };
            if i == j {
                continue;
            }
            let pair = if i < j { (i, j) } else { (j, i) };
            pairs.insert(pair);
        }
    }

    fn wants_events(&self, id: u32) -> bool {
        self.bodies
            .iter()
            .any(|body| body.id == id && body.subscribed)
    }

    fn index_of(&self, id: u32) -> Option<usize> {
        self.bodies.iter().position(|body| body.id == id)
    }

    /// Each body scores the distinct sensor pairs that named it.
    fn apply_pair_scores(&mut self, pairs: &std::collections::BTreeSet<(usize, usize)>) {
        for body in &mut self.bodies {
            body.score = 0.0;
        }
        if !self.sensor_detection {
            return;
        }
        let mut counts = vec![0u32; self.bodies.len()];
        for &(i, j) in pairs {
            if let Some(count) = counts.get_mut(i) {
                *count = count.saturating_add(1);
            }
            if let Some(count) = counts.get_mut(j) {
                *count = count.saturating_add(1);
            }
        }
        for (body, count) in self.bodies.iter_mut().zip(counts) {
            body.score = u16::try_from(count).map_or(f32::from(u16::MAX), f32::from);
        }
    }
}

/// `PhysicsLayer` for this body. Phantom contact uses the dynamic layer so the
/// backend, not this crate, resolves the pair.
fn object_layer(created: CreatedBody, phantom_contact: bool) -> u32 {
    match created.layer {
        BodyLayer::Static => 1,
        BodyLayer::Dynamic => 2,
        BodyLayer::Sensor => 4,
        BodyLayer::Phantom if phantom_contact => 2,
        BodyLayer::Phantom => 7,
        BodyLayer::MovingStatic => 8,
    }
}

fn unit_rotation(q: [f32; 4]) -> Option<[f32; 4]> {
    let length_sq = q.iter().map(|v| v * v).sum::<f32>();
    (length_sq.is_finite() && length_sq >= 1e-8).then(|| q.map(|v| v / length_sq.sqrt()))
}

/// The step-thread wake. A selected physical body was stored as kinematic,
/// so it is not activated. The pending flag is cleared either way.
#[must_use]
pub fn activate_pending(body: CreatedBody) -> Wake {
    if !body.activation_pending {
        return Wake {
            pending: false,
            awake: false,
        };
    }
    Wake {
        pending: false,
        awake: body.motion == BodyMotion::Dynamic,
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{
        BodyLayer, BodyMotion, FlagBody, InsertError, PlacedBody, StepOwner, TableFull,
        activate_pending, create_body,
    };
    use crate::free_flight;

    #[test]
    fn create_time_flags_match_the_recording() {
        let text = std::fs::read_to_string(fixture()).expect("body-flags");
        assert!(text.starts_with("format 1\n"));
        assert!(text.contains("source_scene JoltScene.cs 2798-2819\n"));
        assert!(text.contains("source_select JoltPrim.cs 1856-1894\n"));
        assert!(text.contains("source_layer JoltPrim.cs 2257-2267\n"));
        assert!(text.contains("source_score JoltScene.cs 3135-3154\n"));
        assert!(text.contains("source_pairs JoltScene.cs 3295-3309\n"));
        assert!(text.contains("source_count CollisionFrameTracker.cs 113-120\n"));
        assert_eq!(value(&text, "subscribed_required "), "0");
        let gravity = hex3(value(&text, "gravity "));
        let damping = hex1(value(&text, "linear_damping "));
        let heartbeat = hex1(value(&text, "heartbeat "));
        let steps: u32 = value(&text, "collision_steps ").parse().expect("steps");
        let solid_top = hex1(value(&text, "solid_top "));
        let phantom_bottom = hex1(value(&text, "phantom_bottom "));

        let stay0 = state(&text, "stay", 0);
        let stay9 = state(&text, "stay", 9);
        expect_created("stay", &stay0);
        assert_eq!(stay0.pos, stay9.pos);
        assert_eq!(stay9.vel, [0.0, 0.0, 0.0]);
        assert!(!stay9.awake);

        let fall0 = state(&text, "fall", 0);
        let fall1 = state(&text, "fall", 1);
        let fall9 = state(&text, "fall", 9);
        expect_created("fall", &fall0);
        let fall_wake = activate_pending(create_body(flags_of(&fall0)));
        assert!(!fall_wake.pending && fall_wake.awake);
        assert!(!fall1.pending && fall1.awake);
        assert!(fall9.pos[2] < fall0.pos[2]);
        for beat in [1_u32, 9] {
            let sample = if beat == 1 { &fall1 } else { &fall9 };
            let flight = free_flight(
                fall0.pos, fall0.vel, gravity, damping, heartbeat, steps, beat,
            );
            assert!(
                (flight.position[2] - sample.pos[2]).abs() < 0.001,
                "fall beat {beat} z"
            );
            assert!(
                (flight.velocity[2] - sample.vel[2]).abs() < 0.01,
                "fall beat {beat} vz"
            );
            assert_eq!(sample.pos[0].to_bits(), fall0.pos[0].to_bits());
            assert_eq!(sample.pos[1].to_bits(), fall0.pos[1].to_bits());
        }

        let solid0 = state(&text, "solid", 0);
        let solid9 = state(&text, "solid", 9);
        expect_created("solid", &solid0);
        assert!(solid9.pos[2] > solid_top);

        let phantom0 = state(&text, "phantom", 0);
        let phantom9 = state(&text, "phantom", 9);
        expect_created("phantom", &phantom0);
        assert!(phantom9.pos[2] < phantom_bottom);
        assert!(phantom9.pos[2] < solid9.pos[2]);

        let detect0 = state(&text, "detect", 0);
        let detect1 = state(&text, "detect", 1);
        let overlap0 = state(&text, "overlap", 0);
        let overlap1 = state(&text, "overlap", 1);
        expect_created("detect", &detect0);
        expect_created("overlap", &overlap0);
        let overlap_b1 = state(&text, "overlap-b", 1);
        assert_eq!(detect1.score, 2.0);
        assert_eq!(overlap1.score, 1.0);
        assert_eq!(overlap_b1.score, 1.0);
        let detect2 = state(&text, "detect", 2);
        let overlap2 = state(&text, "overlap", 2);
        let overlap_b2 = state(&text, "overlap-b", 2);
        assert_eq!(detect2.score, 0.0);
        assert_eq!(overlap2.score, 0.0);
        assert_eq!(overlap_b2.score, 0.0);
        assert_eq!(detect2.events, 0);
        assert_eq!(overlap2.events, 0);
        assert_eq!(overlap_b2.events, 0);
        let leave_detect = state(&text, "leave-detect", 1);
        let leave_overlap = state(&text, "leave-overlap", 1);
        let leave_box = state(&text, "leave-overlap-b", 1);
        assert_eq!(leave_detect.score, 2.0);
        assert_eq!(leave_overlap.score, 1.0);
        assert_eq!(leave_box.score, 1.0);
        assert_eq!(leave_detect.events, 0);
        assert_eq!(leave_overlap.events, 0);
        assert_eq!(leave_box.events, 0);
        assert!(text.contains("source_persist JoltPhysicsBackend.cs 1628-1635\n"));
        assert!(!detect1.subscribed && !overlap1.subscribed && !overlap_b1.subscribed);
        assert!(!detect1.wants && !overlap1.wants);
        assert_eq!(detect1.events, 0);
        assert_eq!(overlap1.events, 0);
        assert_eq!(overlap_b1.events, 0);
        let detect_wake = activate_pending(create_body(flags_of(&detect0)));
        assert!(!detect_wake.pending && !detect_wake.awake);

        let held0 = state(&text, "held", 0);
        let held1 = state(&text, "held", 1);
        let held9 = state(&text, "held", 9);
        expect_created("held", &held0);
        let held_wake = activate_pending(create_body(flags_of(&held0)));
        assert!(!held_wake.pending && !held_wake.awake);
        assert!(!held1.pending && !held1.awake);
        assert_eq!(held9.pos, held0.pos);
        assert_eq!(held9.vel, [0.0, 0.0, 0.0]);
    }

    /// The four outcomes are this owner's step, not the recorded sample positions.
    /// Sensor detection off leaves the overlap score at 0. Phantom contact on
    /// stops the crossing. Neither path subscribes to script events.
    #[test]
    fn stepped_flags_come_from_the_owner() {
        let _owner = crate::thread::OwnerGuard::enter();
        let text = std::fs::read_to_string(fixture()).expect("body-flags");
        let gravity = hex3(value(&text, "gravity "));
        let damping = hex1(value(&text, "linear_damping "));
        let heartbeat = hex1(value(&text, "heartbeat "));
        let steps: u32 = value(&text, "collision_steps ").parse().expect("steps");
        let solid_top = hex1(value(&text, "solid_top "));
        let phantom_bottom = hex1(value(&text, "phantom_bottom "));

        let mut owner = scene(gravity, damping, heartbeat, steps);
        place_flags(&mut owner);
        let born = owner.views();
        assert!(!born[3].awake && born[3].pending);
        assert_eq!(born[3].motion, BodyMotion::Dynamic);
        assert_eq!(born[5].layer, BodyLayer::Phantom);
        assert_eq!(born[6].layer, BodyLayer::Sensor);
        assert_eq!(born[9].motion, BodyMotion::Kinematic);
        assert_eq!(born[3].events, 0);
        assert!(!born[3].subscribed);

        owner.heartbeat();
        let beat1 = owner.views();
        assert_eq!(beat1[6].score, 2.0);
        assert_eq!(beat1[7].score, 1.0);
        assert_eq!(beat1[8].score, 1.0);
        assert_eq!(beat1[6].events, 0);
        assert_eq!(beat1[7].events, 0);
        assert_eq!(beat1[8].events, 0);
        assert!(!beat1[6].subscribed && !beat1[7].subscribed && !beat1[8].subscribed);
        assert!(!beat1[9].awake);
        assert_eq!(beat1[9].position[2].to_bits(), 30.5f32.to_bits());

        owner.heartbeat();
        let beat2 = owner.views();
        assert_eq!(beat2[6].score, 0.0);
        assert_eq!(beat2[7].score, 0.0);
        assert_eq!(beat2[8].score, 0.0);
        let recorded_b2 = state(&text, "overlap-b", 2);
        assert_eq!(beat2[8].position[0].to_bits(), recorded_b2.pos[0].to_bits());
        assert_eq!(beat2[8].position[1].to_bits(), recorded_b2.pos[1].to_bits());
        assert_eq!(beat2[8].position[2].to_bits(), recorded_b2.pos[2].to_bits());

        for _ in 0..7 {
            owner.heartbeat();
        }
        let beat9 = owner.views();
        assert!(
            beat9[3].position[2] > solid_top,
            "solid {}",
            beat9[3].position[2]
        );
        assert!(
            beat9[5].position[2] < phantom_bottom,
            "phantom {}",
            beat9[5].position[2]
        );
        assert!(beat9[5].position[2] < beat9[3].position[2]);
        assert_eq!(beat9[9].position[2].to_bits(), 30.5f32.to_bits());
        assert_eq!(beat9[9].velocity, [0.0, 0.0, 0.0]);
        assert!(!beat9[9].awake);
        assert_eq!(beat9[5].events, 0);
        assert!(!beat9[5].subscribed);

        let mut quiet = scene(gravity, damping, heartbeat, steps);
        quiet.sensor_detection = false;
        place_flags(&mut quiet);
        quiet.heartbeat();
        let missed = quiet.views();
        assert_eq!(missed[6].score, 0.0);
        assert_eq!(missed[7].score, 0.0);
        assert_eq!(missed[8].score, 0.0);
        assert_eq!(missed[6].events, 0);

        let mut blocking = scene(gravity, damping, heartbeat, steps);
        blocking.phantom_contact = true;
        place_flags(&mut blocking);
        for _ in 0..9 {
            blocking.heartbeat();
        }
        let stopped = blocking.views();
        assert!(stopped[5].position[2] > phantom_bottom);
        assert_eq!(stopped[5].events, 0);
        assert!(!stopped[5].subscribed);

        let mut leaving = scene(gravity, damping, heartbeat, steps);
        place_flags_with(&mut leaving, hex1(value(&text, "leaving_z ")));
        leaving.heartbeat();
        let left = leaving.views();
        assert_eq!(left[6].score, 2.0);
        assert_eq!(left[7].score, 1.0);
        assert_eq!(left[8].score, 1.0);
        assert_eq!(left[6].events, 0);
        assert_eq!(left[8].events, 0);
        let recorded_leave = state(&text, "leave-overlap-b", 1);
        assert_eq!(
            left[8].position[2].to_bits(),
            recorded_leave.pos[2].to_bits()
        );
    }

    fn scene(gravity: [f32; 3], damping: f32, heartbeat: f32, steps: u32) -> StepOwner {
        StepOwner::new(gravity, damping, heartbeat, steps, 64)
    }

    #[test]
    fn a_full_table_refuses_and_a_removal_frees_the_slot() {
        let _owner = crate::thread::OwnerGuard::enter();
        let mut owner = StepOwner::new([0.0, 0.0, -9.80665], 0.02, 1.0 / 11.0, 6, 2);
        let body = PlacedBody {
            flags: FlagBody {
                physical: true,
                phantom: false,
                volume_detect: false,
                selected: false,
                kinematic: false,
            },
            position: [1.0, 2.0, 3.0],
            half: [0.5, 0.5, 0.5],
        };
        owner.insert(body).expect("first");
        owner.insert(body).expect("second");
        let refused = owner.insert(body).expect_err("third");
        assert_eq!(
            refused,
            InsertError::Full(TableFull {
                configured: 2,
                observed: 3,
            })
        );
        assert_eq!(owner.len(), 2);
        assert!(owner.remove_last());
        owner.insert(body).expect("after remove");
        assert_eq!(owner.len(), 2);
    }

    #[test]
    fn independent_hold_survives_recreation_until_released() {
        let _owner = crate::thread::OwnerGuard::enter();
        let mut owner = scene([0., 0., -9.8], 0.02, 1. / 11., 6);
        let body = PlacedBody {
            position: [180., 180., 20.],
            half: [0.5; 3],
            flags: FlagBody {
                physical: true,
                phantom: false,
                selected: false,
                volume_detect: false,
                kinematic: false,
            },
        };
        let trace = include_str!("../../../fixtures/jolt-record/resize.txt");
        let check = |owner: &StepOwner, phase: &str| {
            let view = owner.view(0).unwrap();
            let line = value(trace, &format!("hold {phase} "));
            let (motion, velocities) = line.split_once(" linear ").unwrap();
            let (linear, angular) = velocities.split_once(" angular ").unwrap();
            let pose = owner.world.as_ref().unwrap().pose(owner.handle(0).unwrap());
            assert_eq!(view.motion.name(), motion, "{phase}");
            assert_eq!(pose.velocity, hex3(linear), "{phase} native velocity");
            assert_eq!(pose.angular, hex3(angular), "{phase} native spin");
            assert_eq!(view.velocity, pose.velocity, "{phase} actor velocity");
            assert_eq!(view.angular, pose.angular, "{phase} actor spin");
        };
        owner.insert(body).unwrap();
        assert!(owner.set_linear_velocity(0, [1., -2., 3.]));
        assert!(owner.set_angular_velocity(0, [-0.25, 0.5, 0.75]));
        owner.set_held(0, true);
        assert!(owner.set_size(0, [257., 1., 1.]).held);
        assert!(!owner.set_size(0, [1.; 3]).held);
        check(&owner, "fitting");
        assert!(owner.set_physical(0, false).applied);
        assert!(owner.set_physical(0, true).applied);
        check(&owner, "recreated");
        owner.set_held(0, true);
        owner.set_held(0, false);
        check(&owner, "released");

        owner.set_held(0, true);
        assert!(owner.set_physical(0, false).applied);
        owner.set_held(0, false);
        owner.set_held(0, true);
        assert!(owner.set_physical(0, true).applied);
        check(&owner, "releasedWhileStatic");
    }

    /// `JoltPrim.Velocity` (1571–1592) caches the value on the actor whatever the
    /// body's kind, and `CreateBodyInternal` (573) hands that cache to the next
    /// body it makes, so a prim carrying a velocity when it is made physical gives
    /// the dynamic body that velocity. Nothing recorded shows it: every beat of the
    /// keyframed physical window has `vx`/`vy` `00000000`, and the spin the
    /// `body-flags.txt` phases carry is what `live_flags.rs` compares.
    #[test]
    fn a_toggle_gives_the_next_body_the_velocity_the_actor_carries() {
        let _owner = crate::thread::OwnerGuard::enter();
        let mut owner = StepOwner::new([0., 0., -9.8], 0.0, 1. / 11., 6, 32);
        owner
            .insert(PlacedBody {
                position: [128., 128., 25.],
                half: [1.; 3],
                flags: FlagBody {
                    physical: false,
                    phantom: false,
                    selected: false,
                    volume_detect: false,
                    kinematic: false,
                },
            })
            .unwrap();
        // A static body, so the cache is the only thing the value lands in.
        owner.set_linear_velocity(0, [1.5, 0., -0.25]);
        assert!(owner.set_physical(0, true).applied);
        let view = owner.views()[0];
        assert_eq!(view.motion, BodyMotion::Dynamic);
        assert_eq!(
            view.velocity,
            [1.5, 0., -0.25],
            "the body came without the velocity the actor carries"
        );
    }

    #[test]
    fn resized_geometry_survives_recreation_and_children_retire_with_their_root() {
        let _owner = crate::thread::OwnerGuard::enter();
        // The link cap at the end of this test reports `region.linkset-prims`,
        // an id the shape store's bound test counts with equality assertions
        // under the crate-wide lock; every test that counts a shared id runs
        // under it.
        let _guard = crate::terrain::test_refusal_lock();
        let mut owner = StepOwner::new([0., 0., -9.8], 0.02, 1. / 11., 6, 32);
        let body = PlacedBody {
            position: [0., 0., 100.],
            half: [1.; 3],
            flags: FlagBody {
                physical: true,
                phantom: false,
                selected: false,
                volume_detect: false,
                kinematic: false,
            },
        };
        let fixture = include_str!("../../../fixtures/jolt-record/resize.txt");
        owner.insert(body).unwrap();
        owner.set_sphere(0);
        owner.set_size(0, [2., 1., 1.]);
        assert!(owner.set_physical(0, false).applied);
        let shape = |owner: &StepOwner| {
            owner
                .world
                .as_ref()
                .unwrap()
                .shape_kind(owner.handle(0).unwrap())
                .unwrap()
        };
        assert!(
            fixture
                .lines()
                .any(|l| l == format!("shape staticEllipsoid {}", shape(&owner)))
        );
        owner.set_size(0, [2.; 3]);
        assert!(owner.set_physical(0, true).applied);
        assert_eq!(
            owner.reply_at(0, true).unwrap().mass.to_bits(),
            u32::from_str_radix(
                fixture
                    .lines()
                    .find_map(|l| l.strip_prefix("mass remadeSphere "))
                    .unwrap(),
                16
            )
            .unwrap()
        );
        assert!(owner.set_physical(0, false).applied);
        assert!(
            fixture
                .lines()
                .any(|l| l == format!("shape staticSphere {}", shape(&owner)))
        );
        let q = [0., 0., 0., 1.];
        for _ in 1..ferroan_diag::MAX_LINKSET_PRIMS {
            assert!(owner.link_part(0, body.position, q, [257., 1., 1.]).applied);
        }
        assert!(!owner.link_part(0, body.position, q, [257., 1., 1.]).applied);
        assert!(owner.remove_last());
        owner.insert(body).unwrap();
        let replacement = owner.set_size(0, [1.; 3]);
        assert!(!replacement.held);
        assert!(!owner.set_linked_size(0, 0, [1.; 3]).applied);
    }

    fn place_flags(owner: &mut StepOwner) {
        place_flags_with(owner, 40.0);
    }

    fn place_flags_with(owner: &mut StepOwner, overlap_b_z: f32) {
        let box_half = [0.5, 0.5, 0.5];
        let slab = [1.5, 1.5, 0.25];
        owner
            .insert(PlacedBody {
                flags: FlagBody {
                    physical: false,
                    phantom: false,
                    volume_detect: false,
                    selected: false,
                    kinematic: false,
                },
                position: [40.0, 40.0, 30.0],
                half: box_half,
            })
            .expect("placed");
        owner
            .insert(PlacedBody {
                flags: FlagBody {
                    physical: true,
                    phantom: false,
                    volume_detect: false,
                    selected: false,
                    kinematic: false,
                },
                position: [80.0, 40.0, 30.5],
                half: box_half,
            })
            .expect("placed");
        owner
            .insert(PlacedBody {
                flags: FlagBody {
                    physical: false,
                    phantom: false,
                    volume_detect: false,
                    selected: false,
                    kinematic: false,
                },
                position: [120.0, 40.0, 27.75],
                half: slab,
            })
            .expect("placed");
        owner
            .insert(PlacedBody {
                flags: FlagBody {
                    physical: true,
                    phantom: false,
                    volume_detect: false,
                    selected: false,
                    kinematic: false,
                },
                position: [120.0, 40.0, 30.0],
                half: box_half,
            })
            .expect("placed");
        owner
            .insert(PlacedBody {
                flags: FlagBody {
                    physical: false,
                    phantom: false,
                    volume_detect: false,
                    selected: false,
                    kinematic: false,
                },
                position: [160.0, 40.0, 27.75],
                half: slab,
            })
            .expect("placed");
        owner
            .insert(PlacedBody {
                flags: FlagBody {
                    physical: true,
                    phantom: true,
                    volume_detect: false,
                    selected: false,
                    kinematic: false,
                },
                position: [160.0, 40.0, 30.0],
                half: box_half,
            })
            .expect("placed");
        owner
            .insert(PlacedBody {
                flags: FlagBody {
                    physical: false,
                    phantom: true,
                    volume_detect: true,
                    selected: false,
                    kinematic: false,
                },
                position: [40.0, 120.0, 40.0],
                half: [2.0, 2.0, 2.0],
            })
            .expect("placed");
        owner
            .insert(PlacedBody {
                flags: FlagBody {
                    physical: true,
                    phantom: false,
                    volume_detect: false,
                    selected: false,
                    kinematic: false,
                },
                position: [40.0, 120.0, 40.0],
                half: [0.25, 0.25, 0.25],
            })
            .expect("placed");
        owner
            .insert(PlacedBody {
                flags: FlagBody {
                    physical: true,
                    phantom: false,
                    volume_detect: false,
                    selected: false,
                    kinematic: false,
                },
                position: [41.0, 120.0, overlap_b_z],
                half: [0.25, 0.25, 0.25],
            })
            .expect("placed");
        owner
            .insert(PlacedBody {
                flags: FlagBody {
                    physical: true,
                    phantom: false,
                    volume_detect: false,
                    selected: true,
                    kinematic: false,
                },
                position: [80.0, 120.0, 30.5],
                half: box_half,
            })
            .expect("placed");
    }

    struct Sample {
        physical: bool,
        phantom: bool,
        volume: bool,
        selected: bool,
        layer: String,
        motion: String,
        pending: bool,
        awake: bool,
        subscribed: bool,
        wants: bool,
        score: f32,
        events: u32,
        pos: [f32; 3],
        vel: [f32; 3],
    }

    fn expect_created(name: &str, sample: &Sample) {
        let created = create_body(flags_of(sample));
        assert_eq!(created.layer.name(), sample.layer, "{name} layer");
        assert_eq!(created.motion.name(), sample.motion, "{name} motion");
        assert_eq!(created.sensor, sample.volume, "{name} sensor");
        assert!(!created.start_active, "{name} start");
        assert_eq!(created.activation_pending, sample.pending, "{name} pending");
        assert_eq!(sample.pending, sample.physical, "{name} pending physical");
        assert!(!sample.awake, "{name} birth awake");
    }

    fn flags_of(sample: &Sample) -> FlagBody {
        FlagBody {
            physical: sample.physical,
            phantom: sample.phantom,
            volume_detect: sample.volume,
            selected: sample.selected,
            kinematic: false,
        }
    }

    fn state(text: &str, name: &str, beat: u32) -> Sample {
        let prefix = format!("state {name} beat {beat} ");
        let line = text
            .lines()
            .find(|line| line.starts_with(&prefix))
            .unwrap_or_else(|| panic!("missing {prefix}"));
        let tok: Vec<&str> = line.split_whitespace().collect();
        assert_eq!(tok.len(), 40, "{line}");
        Sample {
            physical: bit(tok[7]),
            phantom: bit(tok[9]),
            volume: bit(tok[11]),
            selected: bit(tok[13]),
            layer: tok[15].to_string(),
            motion: tok[17].to_string(),
            pending: bit(tok[21]),
            awake: bit(tok[23]),
            subscribed: bit(tok[25]),
            wants: bit(tok[27]),
            score: hex1(tok[29]),
            events: tok[31].parse().expect("events"),
            pos: [hex1(tok[33]), hex1(tok[34]), hex1(tok[35])],
            vel: [hex1(tok[37]), hex1(tok[38]), hex1(tok[39])],
        }
    }

    fn bit(text: &str) -> bool {
        match text {
            "1" => true,
            "0" => false,
            _ => panic!("bit {text}"),
        }
    }

    fn value<'a>(text: &'a str, key: &str) -> &'a str {
        text.lines()
            .find_map(|line| line.strip_prefix(key))
            .unwrap_or_else(|| panic!("missing {key}"))
    }

    fn hex1(text: &str) -> f32 {
        f32::from_bits(u32::from_str_radix(text, 16).expect("hex"))
    }

    fn hex3(text: &str) -> [f32; 3] {
        let mut parts = text.split_whitespace();
        [
            hex1(parts.next().expect("x")),
            hex1(parts.next().expect("y")),
            hex1(parts.next().expect("z")),
        ]
    }

    /// The text of a captured panic. Gated like its only caller, the
    /// debug-only F111 trap test, so release builds do not carry dead code.
    #[cfg(debug_assertions)]
    fn panic_message(payload: Box<dyn std::any::Any + Send>) -> String {
        if let Some(message) = payload.downcast_ref::<String>() {
            return message.clone();
        }
        if let Some(message) = payload.downcast_ref::<&str>() {
            return (*message).to_string();
        }
        String::new()
    }

    /// F111: the fuzzer's 44-byte input builds an owner with
    /// `collision_steps` 2,926,117,517 (`0xAE69028D`, above `i32::MAX`),
    /// inserts the input's box twice and steps it. The `simulate` fallback
    /// then fabricates `i32::MAX` sub-steps and Jolt's Update segfaults on
    /// that count (SIGSEGV in `JPH::PhysicsSystem::Update`, reached from
    /// `heartbeat`). Production builds the owner only from configuration
    /// clamped to 1..=64, so the debug trap in `simulate` refuses the
    /// sequence before it reaches Jolt. The guard is a `debug_assert`, so
    /// this test only exists in debug builds; the release side is covered by
    /// `collision_steps_is_clamped_to_one_through_sixty_four` in
    /// `jolt_config.rs`, which pins the loader clamp the guard relies on in
    /// every profile. The assertion pins the trap to the guard itself: with
    /// these fuzzed values any call in the sequence could trap for an
    /// unrelated reason, and a removed guard crashes the whole test binary
    /// through Jolt instead of failing one test.
    ///
    /// The input's box does not reach Jolt any more. Q108b bounds the
    /// create descriptor at `FlagWorld::add_box`, and this box carries the
    /// finding's infinite position and its negative half extent, so the bound
    /// refuses it. An admissible box seats first instead, filling the owner's
    /// one slot, and the finding's two inserts are then refused by the table
    /// bound as they were before Q108b. That keeps the finding's own
    /// condition — a live body stepped at the fabricated sub-step count — and
    /// does not weaken what this test pins: Q413's isolation runs already
    /// showed the sub-step count alone is the trigger, with sane geometry at
    /// the huge count crashing and the finding's geometry at count 6 running.
    /// The trap still comes from the `collision_steps` guard at the line the
    /// assertion names.
    #[cfg(debug_assertions)]
    #[test]
    fn f111_extreme_step_simulate() {
        let _guard = crate::thread::OwnerGuard::enter();
        let mut owner = StepOwner::new(
            [f32::INFINITY, f32::MAX, 1.0],
            f32::from_bits(0xC493_1FB2),
            f32::MAX,
            2_926_117_517,
            1,
        );
        owner.sensor_detection = true;
        owner.phantom_contact = true;
        owner.inworldz_sizes = true;
        let placed = PlacedBody {
            flags: FlagBody {
                physical: true,
                phantom: false,
                volume_detect: true,
                selected: false,
                kinematic: false,
            },
            position: [f32::from_bits(0x00DC_0000), f32::INFINITY, 257.0],
            half: [f32::MAX, f32::from_bits(0xC493_1FB2), 1.0],
        };
        // Q108b bounds the create descriptor at `FlagWorld::add_box`, and this
        // box carries the finding's infinite position and its negative half
        // extent, so the bound refuses it and the table would stay empty. Seat
        // an admissible box first. This owner is built with `max_bodies` 1, so
        // that one body fills the table and the finding's two inserts are then
        // refused by the table bound — the condition the finding had, a live
        // body stepped at the fabricated sub-step count, rather than an empty
        // table. The crash was the step, and the step is still what traps here.
        let seated = owner.insert(PlacedBody {
            flags: FlagBody {
                physical: true,
                phantom: false,
                volume_detect: false,
                selected: false,
                kinematic: false,
            },
            position: [0.0, 0.0, 30.0],
            half: [0.5, 0.5, 0.5],
        });
        assert!(
            seated.is_ok(),
            "F111: the admissible box did not seat, so the table stays empty"
        );
        let _ = owner.insert(placed);
        let _ = owner.insert(placed);
        let stepped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            // The finding's sequence: a refused simulate, then the heartbeat.
            owner.simulate(0, f32::INFINITY);
            owner.heartbeat();
            owner.integrate_slice(f32::MAX);
            let _ = owner.views();
        }));
        let message = panic_message(
            stepped.expect_err("F111: the fuzzed sequence ran through to Jolt instead of trapping"),
        );
        assert!(
            message.contains("outside the configured 1..=64 range (F111)"),
            "F111: the trap did not come from the collision_steps guard: {message}"
        );
    }

    /// F114: the recorded input is 10 bytes
    /// (`00000000010000000001`). The generated harness reads the five flag
    /// bytes, which set `kinematic` only, and calls `create_body` 20 000
    /// times. That function is a loop-free field mapping, so the recorded
    /// timeout is an artifact of the harness, not of this module. This test
    /// decodes the flags with the finding's reader, checks the mapping
    /// against the literals the pin's `JoltPrim.cs` fixes — layer 241–245,
    /// sensor 578, motion and `StartActive` 581–616, activation 2260–2267 —
    /// and then runs 20 000 calls under a budget.
    #[test]
    fn f114_create_body_completes() {
        fn get_u8(input: &[u8], at: usize) -> u8 {
            input.get(at).copied().unwrap_or(0)
        }

        fn flags_from(input: &[u8]) -> FlagBody {
            FlagBody {
                physical: get_u8(input, 0) != 0,
                phantom: get_u8(input, 1) != 0,
                volume_detect: get_u8(input, 2) != 0,
                selected: get_u8(input, 3) != 0,
                kinematic: get_u8(input, 4) != 0,
            }
        }

        let input: [u8; 10] = [0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x01];
        let flags = flags_from(&input);
        assert!(flags.kinematic);
        assert!(!flags.physical);
        assert!(!flags.phantom);
        assert!(!flags.volume_detect);
        assert!(!flags.selected);

        let created = create_body(flags);
        assert_eq!(created.layer, BodyLayer::MovingStatic);
        assert_eq!(created.motion, BodyMotion::Kinematic);
        assert!(!created.sensor);
        assert!(!created.start_active);
        assert!(!created.activation_pending);

        // The replays prove the budget, not the mapping: comparing each
        // result against one built by the same call would prove nothing
        // (AGENTS.md §6). The mapping is pinned by the literals above.
        let started = std::time::Instant::now();
        for _ in 0..20_000 {
            let flags = std::hint::black_box(flags);
            std::hint::black_box(create_body(flags));
        }
        let elapsed = started.elapsed();
        println!("f114: 20 000 create_body calls in {elapsed:?}");
        assert!(elapsed < std::time::Duration::from_secs(20), "{elapsed:?}");
    }

    /// The step owner's four body-edit refusals, on the pin's rule:
    /// `JoltPrim.Position` (`JoltPrim.cs` 1051), `JoltPrim.Orientation` (1071),
    /// `JoltPrim.Size` (1146) and the linked part's pose and size, each
    /// refused by `NonFiniteGuard` (`NonFiniteGuard.cs` 46, 48-50, 52-53).
    /// Every one leaves the body as it was and returns the unchanged reply,
    /// which says nothing about why, so each reports `physics.prim-finite`.
    /// An admissible value on the same path draws no report, and the refusal
    /// count is read before and after so no other test's edits matter.
    #[test]
    fn a_non_finite_body_edit_reports_and_leaves_the_body_as_it_was() {
        let _owner = crate::thread::OwnerGuard::enter();
        // `region.linkset-prims` is counted by another test under this lock
        // (AGENTS.md §6: a shared counter is only sound under one lock), and
        // this test counts a shared id, so it takes it too.
        let _guard = crate::terrain::test_refusal_lock();
        let mut owner = scene([0., 0., -9.8], 0.02, 1. / 11., 6);
        owner
            .insert(PlacedBody {
                position: [1., 2., 3.],
                half: [0.5; 3],
                flags: FlagBody {
                    physical: true,
                    phantom: false,
                    selected: false,
                    volume_detect: false,
                    kinematic: false,
                },
            })
            .unwrap();
        let hit = || crate::terrain::test_refusals(ferroan_diag::PHYSICS_PRIM_FINITE);
        let extent = |owner: &StepOwner| owner.bodies[0].half.map(|half| half * 2.0);

        // `set_size`, the size the pin guards with `OkSize`.
        let before = hit();
        let reply = owner.set_size(0, [f32::NAN, 1.0, 1.0]);
        assert_eq!(hit(), before + 1, "the refused size drew no report");
        assert!(!reply.applied, "the refusal claims it applied");
        assert_eq!(reply.size, extent(&owner), "the reply moved off the body");
        assert_eq!(extent(&owner), [1., 1., 1.], "the body took a NaN extent");
        let reply = owner.set_size(0, [2.0, 1.0, 1.0]);
        assert!(reply.applied, "the admissible size did not apply");
        assert_eq!(extent(&owner), [2., 1., 1.]);
        assert_eq!(hit(), before + 1, "the admissible size reported");

        // `link_part`, the child's position and size.
        let before = hit();
        let reply = owner.link_part(0, [4.0, f32::NAN, 3.0], [0., 0., 0., 1.], [1.; 3]);
        assert_eq!(hit(), before + 1, "the refused part drew no report");
        assert!(!reply.applied, "the refusal claims it applied");
        assert!(owner.links[0].is_empty(), "the refused part was linked");
        let reply = owner.link_part(0, [4.0, 2.0, 3.0], [0., 0., 0., 1.], [1.; 3]);
        assert!(reply.applied, "the admissible part did not link");
        assert_eq!(owner.links[0].len(), 1);
        assert_eq!(owner.links[0][0].size, [1.; 3]);
        assert_eq!(hit(), before + 1, "the admissible part reported");

        // `set_linked_size`, the same rule on a linked child.
        let before = hit();
        let reply = owner.set_linked_size(0, 0, [f32::NAN, 1.0, 1.0]);
        assert_eq!(hit(), before + 1, "the refused linked size drew no report");
        assert!(!reply.applied, "the refusal claims it applied");
        assert_eq!(
            owner.links[0][0].size, [1.; 3],
            "the child took a NaN extent"
        );
        let reply = owner.set_linked_size(0, 0, [3.0, 1.0, 1.0]);
        assert!(reply.applied, "the admissible linked size did not apply");
        assert_eq!(owner.links[0][0].size, [3., 1., 1.]);
        assert_eq!(hit(), before + 1, "the admissible linked size reported");

        // `set_position`, the pose guard.
        let before = hit();
        let reply = owner.set_position(0, [1.0, f32::INFINITY, 3.0]);
        assert_eq!(hit(), before + 1, "the refused pose drew no report");
        assert!(!reply.applied, "the refusal claims it applied");
        assert_eq!(
            owner.bodies[0].position,
            [1., 2., 3.],
            "the body moved to an infinite pose"
        );
        let reply = owner.set_position(0, [1.0, 2.5, 3.0]);
        assert!(reply.applied, "the admissible pose did not apply");
        assert_eq!(hit(), before + 1, "the admissible pose reported");

        // `set_rotation`, the orientation guard. Only a component that is not
        // a number is this id's; a finite quaternion under
        // `MinQuaternionLengthSq` is a degenerate rotation, not a non-finite
        // input, and the row says so.
        let before = hit();
        let turned = owner.bodies[0].actor_rotation;
        let reply = owner.set_rotation(0, [f32::NAN, 0.0, 0.0, 1.0]);
        assert_eq!(hit(), before + 1, "the refused rotation drew no report");
        assert!(!reply.applied, "the refusal claims it applied");
        assert_eq!(
            owner.bodies[0].actor_rotation, turned,
            "the body took a NaN orientation"
        );
        // A half turn about Z, exact in binary, so the literal is not an
        // approximation of a constant (`clippy::approx_constant`) and the
        // quaternion needs no renormalising on the way in.
        let reply = owner.set_rotation(0, [0.0, 0.0, 1.0, 0.0]);
        assert!(reply.applied, "the admissible rotation did not apply");
        assert_eq!(hit(), before + 1, "the admissible rotation reported");
    }

    fn fixture() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/jolt-record/body-flags.txt")
    }
}
