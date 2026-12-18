// Copyright (c) 2026 Legion Builds
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.PhysicsModules.Jolt.Backend/JoltPhysicsBackend.cs
//   (CreateCharacter 3024-3138, IsFinite/IsUsable 2033-2041,
//   SupportRadiusOf 3170, MakeCharacterSettings 3172-3187,
//   LooseObjectInStep 3255-3281, BuildStandingCapsule 3744-3758,
//   RemoveCharacter 3760-3793, SetCharacterTransform 3795-3807,
//   ReGroundCharacter 3819-3839, CharacterShapeMaxPenetrationDepth 3862,
//   SetShapeWithoutScratch 3864-3865, SetCharacterShape 3867-3902,
//   SetCharacterMass 3904-3912, ReplaceCharacterForSupportRadius
//   3917-3932, SetCharacterMovement 3954-3966, ApplyPushes 4031-4062,
//   StepCharacter 4102-4319, SetClear 4335-4343,
//   SetCharacterBuoyancy 4428-4434, DefaultCollideSettings 4734-4745,
//   OverlapBox 4776-4799, CollectUniqueBodies 4894-4912, the Step phase 1
//   at 5131-5147 and the record at 5530-5589),
//   KanikaBreed/OpenSim-Tranquillity at
//   41f18f983bb2bfc82e033fed410d361ba57d5aa4.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors.
// SPDX-License-Identifier: MPL-2.0

//! The avatar: a Jolt `CharacterVirtual` stepped outside `Update2`, its query
//! marker body, and the record `StepCharacter` reads.
//!
//! `CreateCharacter` (3024) builds the Z-up standing capsule, the character
//! settings, the controller and the kinematic query marker on the AvatarQuery
//! layer. The Step phase 1 (5131-5147) steps every controller before the
//! solve, so it sees the world at frame start, and syncs each marker to the
//! just-stepped pose. `StepCharacter` (4102) is the motion path: ground
//! velocity, jump, the ground hold, the split gravity, the flying branch's
//! full 3D control, the pushes, the Z-up stair settings, the extended update,
//! the late gravity and the placed set-out.
//! `RemoveCharacter` (3760) is the lifecycle counterpart:
//! the marker body first, then the controller, then the two shapes.
//!
//! The third recording, `avatar-stand-up-inside.txt`, is the harness's own
//! stand-up-inside scenario: the avatar is added a second into the run, at
//! the middle of a fixed 2 m cube with no clearance check, and Jolt's
//! character moves it out in the first step. That step closes the placed
//! set-out (4287-4292), `SetClear` (4335-4343) and the refresh after a
//! set-out (4312-4318) bit for bit: the avatar reports no speed for the
//! step, stands clear of the cube's face and finds the terrain as its
//! ground again.
//!
//! Q145 (P3.13b) adds four more. `avatar-run.txt` is the harness's run
//! scenario: the walk request with always-run on, as ScenePresence sends both,
//! so the intent is the run factor's speed against the walk recording's and the
//! two report distinct steady speeds. `avatar-buoyancy-1.txt` and
//! `avatar-buoyancy-half.txt` are the harness's ledge scenarios at the gravity
//! scale's two non-zero points: `gz = Gravity.Z * (1f - rec.Buoyancy)` (4118)
//! is zero at buoyancy 1, so the avatar leaves the platform with no ground hold
//! and no stick-to-floor and holds its height across the air, and half of
//! gravity at 0.5, so it falls at half. `avatar-fly-buoyancy.txt` is the
//! harness's fly scenario with an attachment's buoyancy on the actor: the
//! flying branch (4148-4164) reads no `gz`, the late gravity needs a `falling`
//! the flying branch never sets, and `stick` short-circuits on `Flying`, so
//! that run and the same scenario with no buoyancy answer the same bits.
//! `SetCharacterBuoyancy` (4428) is the writer the scale needs, and
//! `set_character_buoyancy` is this port's. The hover spring keeps no writer
//! here (below), so the pin's `!hovering` terms are inert in this port and the
//! scale cannot reach a hovering avatar.
//!
//! Q146 (P3.13c) adds four more. `avatar-fly-up.txt` and
//! `avatar-fly-down.txt` are the harness's straight-up and straight-down
//! flights at the fly request: `JoltCharacter.DesiredVelocity`
//! (`JoltCharacter.cs` 254-265) scales the whole intent by the fly factor and
//! the downward part by the fly-down factor, the flying branch (4148-4164)
//! reads no gravity, and the runs report Second Life's 16.00 and 22.87 m/s
//! with no horizontal leak (`AvatarSpeedTests.cs` 63-68).
//! `avatar-fly-to-walk.txt` is the fly scenario with ScenePresence's fly-off
//! mid-run (`ScenePresence.cs` 2917-2921): `Flying` goes false and the walk
//! request takes over at the first input at or after 1 s, the recording
//! carries the beat as `walk_at`, and the avatar falls to the course and
//! walks. `avatar-mass.txt` is a backend-direct probe of the controller mass
//! switch (4256-4262): while the avatar flies the controller carries
//! `FlyingCharacterMass` (4379, 0.001 kg) so it presses nothing it touches
//! with its weight, and the record's own `Mass` — the real avatar mass the
//! strike spends (`Strike` 3426, reached from `StrikeAvatarInTheWay` 3693;
//! the strike path 3630-3645 is a later row's) — stays untouched by every
//! step.
//!
//! Q148 (P3.14b) adds the step-up gate's sweep and six more recordings.
//! `LooseObjectInStep` (3255-3281) is ported as `loose_object_in_step`, over
//! an `OverlapBox` query (4776-4799) of its own: the box's own convex
//! radius, no wake margin, Jolt's default collide settings (4734-4745), the
//! Dynamic filter, and the eight-body cap in first-hit order
//! (`CollectUniqueBodies` 4894-4912). The step reads it at 4246, and
//! `the_step_turns_the_step_up_off_for_a_loose_box` closes the wiring: a
//! dynamic box in the feet path hands the controller zero step-up and a
//! static box in the same place the descriptor's step height.
//! `avatar-platform.txt` and `avatar-platform-drop.txt` are the harness's
//! own platform scenarios: the avatar stands on the fixed 4 x 4 x 0.5 m box
//! whose top is 3 m above the course at (170, 60), and a second arrives 3 m
//! above that box, falls and lands on it — the same `StepCharacter` path with
//! a prim as the ground. `avatar-stand-15.txt` and `avatar-stand-60.txt` run
//! the harness's stand at 15 and 60 degrees: inside the descriptor's
//! MaxSlopeAngle (50 degrees) the ground hold answers and the avatar neither
//! creeps nor moves; outside it the ground state is OnSteepGround, gravity
//! resumes (4205) and collide-and-slide sends it down the face to the flat,
//! where the step's zeroed horizontal intent and the hold stop it.
//! `avatar-stairs.txt` is the oracle's own staircase — three fixed boxes, two
//! 0.3 m risers inside the StepHeight (0.45) and a wall whose 0.6 m riser is
//! over it: the avatar steps up the two treads and is stopped at the wall's
//! face, asked velocity still the walk and reported velocity gone.
//! `avatar-loose-gate.txt` is a backend-direct probe of the pin's private
//! method itself, reflected and asked at ten cases over a settled character:
//! the dynamic box in the feet path is the one true verdict, and each of the
//! nine false ones removes a term — the ground state, the Dynamic filter, the
//! reach, the lateral and vertical extents, the swept floor's lift, the speed
//! floor, the record's motion, the Flying flag. The recording's case lines
//! compare against the port's own gate read-out, `read_character_step_up_gate`,
//! so a term wrong in the port answers where the pin answers, and the
//! trajectory half of "the avatar does not step up onto the loose object" —
//! the box being pushed and moved out of the capsule — is the contact row's
//! mechanism (P3.14c, Q149).
//!
//! Paths these recordings cannot reach are left to their own rows. Each
//! is provably inert here because the state it reads has no writer in this
//! port, and the scene holds no body that could produce it:
//!   - the contact listener, `WireCharacter`, `NoteCharacterBodyContact`,
//!     `FinishCharacterContacts`, `CarriedVelocity` and the loose-object
//!     handling's push half (the contact row, P3.14c): the gate's sweep is
//!     ported (Q148) and answers in a scene with dynamic bodies, but
//!     `LooseAtSide` has no writer here, the controller's contact settings
//!     stay Jolt's defaults, and no scenario recording places a dynamic body
//!     an avatar meets, so the step-up stays on in every recorded step; the
//!     loose object's own motion — the push, `MoveOutOfCapsule` and the
//!     strike — is that row's mechanism;
//!   - `SweepCharacterAgainstSensors` (the sensor rows): the scene holds no
//!     sensor;
//!   - `StrikeAvatarsInTheWay` and `UpdateCastBySpeed` (the avatar rows):
//!     nothing in the scene moves fast enough to strike and no second avatar
//!     exists;
//!   - the hover spring and the constant force (`SetCharacterHover`,
//!     `SetCharacterConstantForce`, `AdvanceForceCarry`, `CapLength`,
//!     `FinishForceCarry`): `HoverAt` and `ForceAcceleration` have no writer
//!     here, so `hovering` and `forced` are always false;
//!   - the arrival carry, whole: the writer `SetCharacterCarry`
//!     (3989-3997), `StepCharacter`'s reads of `Carry` on the ground
//!     (4213-4214) and in flight (4154-4158) and `RelaxArrivalCarry`
//!     (4008-4021) leave with the writer that brings them, the avatar push
//!     row's: the pin's one caller is the arrival momentum,
//!     `JoltCharacter.SetMomentum` (`JoltCharacter.cs` 378-389, the call at
//!     387). Neither recording sets a carry and the pinned harness has no
//!     carry scenario, so the fade's bits — including the
//!     `MathF.Exp(-dt / 0.1)` ground branch — have no pin-side evidence
//!     here, and a writerless fade would ship unreachable and unverified;
//!   - `AddCharacterImpulse` and `FadePush` (the push row): nothing sets
//!     `Push` or `PendingPush` in the scenario recordings, so `pushed` is
//!     always false and `ApplyPushes` returns the velocity it was given
//!     there. Its own arithmetic is not left unverified: the fourth
//!     recording, `avatar-pushes.txt`, drives the pinned backend directly
//!     and `apply_pushes_matches_the_recording` closes every vector's
//!     returned velocity and written fields bit for bit, under three caps
//!     (5, 0 and NaN). In the scenario recordings `ApplyPushes` still runs
//!     in full: its `-0.0`-to-`+0.0` component adds are part of the
//!     recorded bits, and its allowance refill runs every recorded step
//!     exactly as the pin's does (4040) — though no recorded bit observes
//!     the refill, because the pin's own bound is the cap (4047) and the
//!     allowance's consumers (`AddCharacterImpulse` 3981-3984 and 3435)
//!     are the push row's.
//!
//! `SetCharacterWantsContactEvents` waits for the contact row with the
//! listener it gates.

use super::{
    INVALID_BODY, LAYER_AVATAR, LAYER_DYNAMIC, LAYER_QUERY, NativeError, RegionScene,
    convex_radius, identity_quat, native_vec, quarter_turn_x, system_lock, zero_vec,
};
use crate::character::{MarkerDesc, at_least, lesser};
use oxijolt_sys::*;
use std::os::raw::c_void;
use std::sync::atomic::AtomicU32;

/// `PushStrengthBaseNewtons` (714): the descriptor's push strength scales to
/// the controller's `MaxStrength` by it.
pub(crate) const PUSH_STRENGTH_BASE_NEWTONS: f32 = 100.0;

/// `PlacedSetOutSlack` (4323): how much further than its velocity takes it (m)
/// a placed avatar may move before the move counts as a set-out.
const PLACED_SET_OUT_SLACK: f32 = 0.01;

/// `SetOutClearance` (4326): how far (m) past Jolt's character padding a set
/// out avatar is left from what it was set out of.
const SET_OUT_CLEARANCE: f32 = 0.01;

/// `FlyingCharacterMass` (4379, read at 4260): the mass (kg) the controller
/// carries while the avatar flies, so it presses nothing it touches with its
/// weight.
const FLYING_CHARACTER_MASS: f32 = 0.001;

/// `CharacterShapeMaxPenetrationDepth` (3862): `float.MaxValue`.
/// `CharacterVirtual::SetShape` draws on the joltc TempAllocator only to test
/// the new shape for penetration, and it does that only below this depth
/// (CharacterVirtual.cpp:1550 at v5.6.0); at it the shape is exchanged and no
/// allocator is touched. Every swap in this port goes through
/// [`RegionScene::set_character_shape`] at this one value, as the pin's does
/// through `SetShapeWithoutScratch` (3864-3865).
const CHARACTER_SHAPE_MAX_PENETRATION_DEPTH: f32 = f32::MAX;

/// `MinQuaternionLengthSq` (2037): an orientation below this length squared
/// is unusable.
const MIN_QUATERNION_LENGTH_SQ: f32 = 1e-8;

/// The `ExtendedUpdateSettings` defaults JoltPhysicsSharp 2.22.0's
/// constructor gives (its `WalkStairsMinStepForward` and
/// `WalkStairsStepForwardTest`; `StickToFloorStepDown`, `WalkStairsStepUp`
/// and `WalkStairsStepDownExtra` are overwritten by the Z-up remap or zero).
pub(crate) const STEP_MIN_FORWARD: f32 = 0.02;
pub(crate) const STEP_FORWARD_TEST: f32 = 0.15;

/// `MathF.Cos(MathUtil.DegreesToRadians(75f))`, the constructor's
/// `WalkStairsCosAngleForwardContact`: `75f * (PI / 180f)` then the cosine,
/// `3E8483EF` on the pinned toolchain and recorded in both avatar files.
pub(crate) fn stairs_cos_angle() -> f32 {
    (75.0f32 * (std::f32::consts::PI / 180.0f32)).cos()
}

/// One character's readout: what the drain's `BuildCharacterState` (4079)
/// and the record's own fields report. The live controller pose, the
/// reported and asked velocities, the ground handle and its flags, the
/// marker's synced pose and the awake-body count.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SceneCharacterState {
    pub position: [f32; 3],
    /// `rec.MovedVelocity`: how far the last step really moved it, plus the
    /// gravity it gained after the move.
    pub linear_velocity: [f32; 3],
    /// `rec.StepVelocity`: the velocity the last step asked for.
    pub asked_velocity: [f32; 3],
    /// The ground body's scene handle, 0 when there is none.
    pub ground: u32,
    /// The ground body is the region terrain. The scene's only body on the
    /// terrain layer is `terrain_body`, so the handle comparison is the
    /// record's `Layer == Terrain`.
    pub ground_is_terrain: bool,
    pub supported: bool,
    /// Standing on a slope too steep to hold.
    pub sliding: bool,
    pub ground_normal: [f32; 3],
    /// `JPH_GroundState`: 0 OnGround, 1 OnSteepGround, 2 NotSupported,
    /// 3 InAir.
    pub ground_state: u8,
    /// The query marker's synced position; zero when the marker was refused.
    pub marker: [f32; 3],
    /// The marker's scene handle; 0 when there is none.
    pub marker_handle: u32,
    /// The marker's Jolt body id, 0 when there is none.
    pub marker_body: u32,
    /// `JPH_PhysicsSystem_GetNumActiveBodies(Rigid)`.
    pub active: u32,
    /// `rec.Placed`: put where it was by the caller since its last step.
    pub placed: bool,
    /// `rec.UserData`, the descriptor's user data.
    pub user_data: u32,
}

/// The size probe's read-out (Q151): what `SetCharacterShape` (3867-3902) and
/// `SetCharacterMass` (3904-3912) leave of the record and of the controller,
/// so `avatar-size.txt`'s `before_*` and `after_*` lines compare against what
/// the port really carries instead of against a second derivation of the two
/// methods inside the test.
#[cfg(test)]
pub struct SceneCharacterShape {
    /// `rec.CapsuleHalfHeight` and `rec.CapsuleRadius` (5542-5543), the
    /// record's unclamped copies of what the setter was given.
    pub capsule_half_height: f32,
    pub capsule_radius: f32,
    /// `rec.SupportRadius` (5544): the radius the supporting plane was built
    /// from, and the field the rebuild at 3893 decides on.
    pub support_radius: f32,
    /// `rec.Mass` (5562): what a loose object striking the avatar meets, and
    /// what `StepCharacter` reads at 4260.
    pub mass: f32,
    /// `CharacterVirtual.Mass`, the property 4261-4262 writes: the mass the
    /// controller carries against its supports. It follows the record only at
    /// a step, or at a rebuild that takes the record's mass into its settings.
    pub controller_mass: f32,
    /// `JoltCharacter.StandHalf` (90), the actor's own sum of the two capsule
    /// fields, which the terrain-edit lift reads.
    pub stand_half: f32,
    /// `rec.MarkerBodyId` (3890-3892) and the marker's scene handle: the body
    /// the query marker keeps across a size change.
    pub marker_body: u32,
    pub marker_handle: u32,
    /// `rec.UserData` (5536), the descriptor's user data.
    pub user_data: u32,
    /// `JPH_CharacterVirtual_GetID`: the controller's `CharacterID`, which
    /// Jolt's counter hands out (CharacterID.h 74-92). A size change that
    /// moves the supporting radius rebuilds the controller and takes a new
    /// id; one that does not keeps the old.
    pub controller_id: u32,
    /// The supporting plane the controller carries (3176-3177), read back
    /// through `JPH_CharacterBase_GetSupportingVolume`. Its distance is
    /// `-SupportRadiusOf(rec.CapsuleRadius)`, so it says whether the plane the
    /// controller was built over is the new radius's.
    pub support_plane_distance: f32,
}

/// The loose-gate probe's read-out (Q148): the step-up gate's verdict for one
/// character at one explicit velocity and dt, with the controller state the
/// gate read — the position bits, the ground state, the ground body id and
/// the supported flag — so a recording's case lines compare against what the
/// port's gate really saw and not against a second derivation of 3255-3281
/// inside the test.
#[cfg(test)]
pub struct GateReadout {
    pub verdict: bool,
    pub position: [f32; 3],
    /// `JPH_GroundState`: 0 OnGround, 1 OnSteepGround, 2 NotSupported,
    /// 3 InAir.
    pub ground_state: u8,
    /// The ground body's Jolt body id, the controller's `GroundBodyId`.
    pub ground: u32,
    pub supported: bool,
}

/// The position probe's read-out (Q150): the controller's pose and its raw
/// ground id, what `SetCharacterTransform` (3795-3807) writes and what
/// `ReGroundCharacter` (3819-3839) clears, read back through the Jolt getters.
/// The pin's probe (`avatar-position.txt`) reflects the same fields off the
/// controller and the record, so the recording's writes and refusals compare
/// against what the port really carries: the rotation and the controller's own
/// velocity are in no state line, and the scene state's ground is the scene
/// handle while the pin's trace names the Jolt id.
#[cfg(test)]
pub struct PoseReadout {
    /// `CharacterVirtual.Position`, the controller's own pose.
    pub position: [f32; 3],
    /// `CharacterVirtual.Rotation`, which the position set writes beside the
    /// position.
    pub rotation: [f32; 4],
    /// `CharacterVirtual.LinearVelocity`, the controller's own velocity — the
    /// lane a position set carries and a reground clears.
    pub linear_velocity: [f32; 3],
    /// The ground body's Jolt body id, the controller's `GroundBodyId`, raw:
    /// `u32::MAX` (the invalid id) when the controller has touched no ground.
    pub ground: u32,
}

/// One character: the controller, the two shapes it references, its query
/// marker, and the `JoltCharacterRecord` fields (5530) `StepCharacter`
/// reads. The tuning fields the step does not read stay with the descriptor
/// that built the controller; the contact row adds what it reports.
pub(crate) struct CharacterEntry {
    pub(crate) handle: u32,
    pub(crate) character: *mut JPH_CharacterVirtual,
    /// The Z-up rotated capsule the settings and the marker body share.
    pub(crate) wrapper: *mut JPH_Shape,
    /// The Y-up capsule the wrapper references.
    pub(crate) inner: *mut JPH_Shape,
    /// The marker's Jolt body id; 0 when the body table refused it.
    pub(crate) marker: u32,
    /// The marker's scene handle; 0 when there is none.
    pub(crate) marker_handle: u32,
    // The record fields the step reads and writes.
    pub(crate) desired: [f32; 3],
    pub(crate) jump_requested: bool,
    pub(crate) flying: bool,
    pub(crate) push: [f32; 3],
    pub(crate) pending_push: [f32; 3],
    pub(crate) push_allowance: f32,
    pub(crate) step_velocity: [f32; 3],
    pub(crate) moved_velocity: [f32; 3],
    pub(crate) placed: bool,
    pub(crate) jump_speed: f32,
    pub(crate) mass: f32,
    pub(crate) step_height: f32,
    /// `LooseAtSide`: the contact row sets it from a side contact; nothing
    /// here does, so the step-up stays on.
    pub(crate) loose_at_side: bool,
    /// `Buoyancy`: `SetCharacterBuoyancy` (4428) writes it through
    /// `set_character_buoyancy`, and the gravity scale at 4118 reads it. Zero
    /// until a worn attachment sets one (Q145).
    pub(crate) buoyancy: f32,
    /// `JoltCharacter.StandHalf` (90): the descriptor's capsule half-height
    /// plus its radius, the seat geometry the terrain-edit lift reads
    /// (`ReGroundAvatarsOnTerrainChange`, `JoltScene.cs` 3672-3689). The
    /// descriptor the lift's law produces carries `CapsuleFromSize`'s own
    /// floors, as the C# instance's capsule does.
    pub(crate) stand_half: f32,
    /// `JoltCharacterRecord.CapsuleHalfHeight` and `CapsuleRadius`
    /// (`JoltPhysicsBackend.cs` 3070-3071): the descriptor's own values, the
    /// record's unclamped copy. The step-up gate's sweep reads the pair to
    /// find the avatar's feet (3264-3265), as it reads `rec.StepHeight` (Q148).
    pub(crate) capsule_half_height: f32,
    pub(crate) capsule_radius: f32,
    /// `JoltCharacterRecord.SupportRadius` (5544): the radius the supporting
    /// plane was built from, `SupportRadiusOf` (3170) over the descriptor's.
    /// `CharacterVirtual` takes its supporting volume only at creation (joltc
    /// has no call to change it, 3168-3169), so a size change that moves the
    /// radius rebuilds the controller (`ReplaceCharacterForSupportRadius`,
    /// 3917-3932) and this is the field that decides it (3893).
    pub(crate) support_radius: f32,
    /// `JoltCharacterRecord.MaxSlopeAngle` (5545) and `PushStrength` (5547):
    /// the record's own copies of the descriptor's tuning. A rebuild reads
    /// them back (3920) with the record's mass and its new radius, so the port
    /// keeps them per character rather than re-deriving them from a descriptor
    /// that no longer exists.
    pub(crate) max_slope_angle: f32,
    pub(crate) push_strength: f32,
    pub(crate) user_data: u32,
    /// Test read-out only: the `ExtendedUpdateSettings` the last step handed
    /// `CharacterVirtual.ExtendedUpdate`, or `None` before the first step.
    /// The pin builds them as a local at 4250 and keeps none — its one
    /// per-step event, `CharacterStepped` (4375), carries a
    /// `CharacterStepTrace` (5590) whose six fields are no setting — so the
    /// port records what it passed and the recording's compare reads that
    /// back instead of deriving 4249's condition a second time in the test.
    /// The field exists in a test build alone: `read_character_extended_update`
    /// is its only reader and that is `#[cfg(test)]` too, so no production
    /// build carries it.
    #[cfg(test)]
    pub(crate) last_extended: Option<JPH_ExtendedUpdateSettings>,
}

impl RegionScene {
    /// `CreateCharacter` (3024). The descriptor's position must be finite and
    /// its orientation usable (2033-2041); C# throws there, the thread API
    /// answers `Bounds`. Every other float field must be finite too — the pin
    /// does not check them, and a NaN half-height or radius would survive the
    /// `BuildStandingCapsule` (3744) `MathF.Max(0.01f, …)` clamps, which keep
    /// a NaN, and reach the capsule: `JPH_CapsuleShape_Create` never returns
    /// null (joltc.cpp 2638-2644), so no `Cook` refusal can fire on it, and
    /// the NaN would reach the controller and, through the query marker, the
    /// broadphase. Ferroan refuses any non-finite field with `Bounds` before
    /// allocating anything, the way the pin's own mutator policy (2042-2044:
    /// a non-finite value is "never passed to Jolt") does for the setters;
    /// the gap is recorded in TRANQUILLITY_BUGS.md as TB276. The capsule
    /// clamps like `BuildStandingCapsule` for the finite values.
    ///
    /// The controller is stepped outside the solve; the marker is a kinematic
    /// body on the AvatarQuery layer that never enters it, so a body-table
    /// refusal leaves the character walking without one (3105-3113), reported
    /// through `physics.scene-bodies` as the table bound it is. A null
    /// creation settings is an allocation failure and not that bound: the call
    /// answers `System` and the controller and the two shapes leave with it,
    /// counting no refusal.
    ///
    /// The character count itself is a Ferroan bound: Pin9's `_characters`
    /// `HandleTable` doubles when full (5388-5420) and `CreateCharacter` has
    /// no count check, so `add_character` refuses a character past
    /// `REGION_MAX_CHARACTERS` live characters with `Bounds` before any
    /// allocation and stores nothing for it, reported through
    /// `physics.scene-characters`. Removal frees the slot, so the bound
    /// counts live characters, not arrivals.
    pub(crate) fn add_character(&mut self, desc: &MarkerDesc) -> Result<u32, NativeError> {
        if self.characters.len() >= super::REGION_MAX_CHARACTERS {
            ferroan_diag::refuse(
                ferroan_diag::PHYSICS_SCENE_CHARACTERS,
                ferroan_diag::Kind::Hard,
                super::REGION_MAX_CHARACTERS as u64,
                self.characters.len() as u64 + 1,
                "physics.scene",
            );
            return Err(NativeError::Bounds);
        }
        // The pin guards only the position and the orientation (3037) and
        // lets a non-finite tuning field through to the capsule and the
        // controller (TB276); Ferroan refuses any non-finite field here,
        // before any allocation.
        if !desc.position.iter().all(|v| v.is_finite())
            || !usable_orientation(desc.orientation)
            || !desc.half_height.is_finite()
            || !desc.radius.is_finite()
            || !desc.mass.is_finite()
            || !desc.friction.is_finite()
            || !desc.max_slope_angle.is_finite()
            || !desc.step_height.is_finite()
            || !desc.push_strength.is_finite()
            || !desc.jump_speed.is_finite()
        {
            return Err(NativeError::Bounds);
        }
        let push_allowance = at_least(0.0, self.settings.avatar_push_max_speed);
        let position = vec3(desc.position);
        let rotation = quat(desc.orientation);
        let handle;
        let marker;
        let _guard = system_lock();
        // SAFETY:
        // Ownership: the capsule, the wrapper and the controller are created
        // here; on every failure path below the objects already created are
        // destroyed before the error returns, and the one that survives goes
        // into the entry, whose destroys are `remove_character` and `Drop`.
        // The marker body is created through the body interface and removed
        // the same way. `cook_standing_capsule` hands its pair over on the one
        // path that returns it and destroys both on every other.
        // Lifetime: `desc`, `settings`, `position` and `rotation` are locals
        // or borrows the creates copy out of before returning; the entry
        // stores copies of the tuning fields, not pointers into them.
        // Threading: the caller is the physics thread and holds
        // `system_lock`, so no `Update2` or destroy runs during the creates.
        // Bounds: the capsule clamps are the C# `MathF.Max` values, taken
        // inside `cook_standing_capsule`; the marker layer is `LAYER_QUERY`,
        // one of the ten configured layers; at most one body is added, against
        // the table the system was created with; the entry this pushes is one
        // of at most `REGION_MAX_CHARACTERS`, checked before this block runs.
        unsafe {
            let (wrapper, inner) = cook_standing_capsule(desc.half_height, desc.radius)?;
            // MakeCharacterSettings (3172) over the `Init` defaults; the
            // cooked wrapper is the one field the settings take from here.
            let mut settings = character_settings(desc, &self.settings);
            settings.base.shape = wrapper.cast_const();
            let character = JPH_CharacterVirtual_Create(
                &settings,
                &position,
                &rotation,
                u64::from(desc.user_data),
                self.system,
            );
            if character.is_null() {
                JPH_Shape_Destroy(wrapper);
                JPH_Shape_Destroy(inner);
                return Err(NativeError::System);
            }
            JPH_CharacterBase_SetMaxSlopeAngle(base(character), desc.max_slope_angle);
            JPH_CharacterVirtual_SetUserData(character, u64::from(desc.user_data));
            let mut marker_id = 0u32;
            let mut marker_slot = 0u32;
            let creation = JPH_BodyCreationSettings_Create3(
                wrapper.cast_const(),
                &position,
                &rotation,
                JPH_MotionType_Kinematic,
                LAYER_QUERY,
            );
            if creation.is_null() {
                // A null creation settings is an allocation failure, not the
                // body table being full: the call answers `System` as the null
                // controller above does, and the body-table bound (`physics.
                // scene-bodies`) is the `INVALID_BODY` path's alone (3099-3105)
                // — reporting it here would name a bound the attempted count
                // had not reached. The controller and the two shapes leave
                // together, controller first as `remove_character` orders them.
                JPH_CharacterBase_Destroy(base(character));
                JPH_Shape_Destroy(wrapper);
                JPH_Shape_Destroy(inner);
                return Err(NativeError::System);
            }
            JPH_BodyCreationSettings_SetUserData(creation, u64::from(desc.user_data));
            let id = JPH_BodyInterface_CreateAndAddBody(
                self.bodies,
                creation,
                JPH_Activation_DontActivate,
            );
            JPH_BodyCreationSettings_Destroy(creation);
            if id == INVALID_BODY {
                self.refuse_marker();
            } else {
                marker_id = id;
                self.register_handle(id);
                marker_slot = self.handles.get(&id).copied().unwrap_or(0);
                // Q162 (P3.20c): the record `CreateCharacter` makes for the
                // marker (`JoltPhysicsBackend.cs` 3116, Pin9) is a marker's:
                // `PushContact`'s stamp skips its pairs (1621), as it skips
                // an avatar marker's in C#.
                if let Some(law) = self.sink.law() {
                    law.carry_marker(id);
                }
            }
            handle = self.char_slots.add();
            marker = marker_id;
            self.characters.push(CharacterEntry {
                handle,
                character,
                wrapper,
                inner,
                marker: marker_id,
                marker_handle: marker_slot,
                desired: [0.0; 3],
                jump_requested: false,
                flying: false,
                push: [0.0; 3],
                pending_push: [0.0; 3],
                push_allowance,
                step_velocity: [0.0; 3],
                moved_velocity: [0.0; 3],
                placed: true,
                jump_speed: desc.jump_speed,
                mass: desc.mass,
                step_height: desc.step_height,
                loose_at_side: false,
                buoyancy: 0.0,
                stand_half: desc.half_height + desc.radius,
                capsule_half_height: desc.half_height,
                capsule_radius: desc.radius,
                // `SupportRadius = SupportRadiusOf(desc.CapsuleRadius)`
                // (3072): the same 0.01 floor `BuildStandingCapsule` (3744)
                // puts under the shape it cooked.
                support_radius: at_least(0.01, desc.radius),
                max_slope_angle: desc.max_slope_angle,
                push_strength: desc.push_strength,
                user_data: desc.user_data,
                #[cfg(test)]
                last_extended: None,
            });
        }
        self.note(format!(
            "AddCharacter handle={handle} marker={marker:08X} mass={:08X} slope={:08X} \
             strength={:08X} user={}",
            desc.mass.to_bits(),
            desc.max_slope_angle.to_bits(),
            (at_least(0.0, desc.push_strength) * PUSH_STRENGTH_BASE_NEWTONS).to_bits(),
            desc.user_data,
        ));
        Ok(handle)
    }

    /// The marker's body-table refusal (3099-3105): the character keeps
    /// walking and queries do not see it. C# counts it; the readout reports
    /// it through the body-table bound.
    fn refuse_marker(&self) {
        ferroan_diag::refuse(
            ferroan_diag::PHYSICS_SCENE_BODIES,
            ferroan_diag::Kind::Hard,
            u64::from(self.settings.max_bodies),
            self.held_bodies() as u64 + 1,
            "physics.scene",
        );
    }

    /// `SetCharacterMovement` (3954): the intent the next step reads. C#
    /// drops a non-finite desired velocity and counts it; the thread API
    /// answers that refusal.
    pub(crate) fn set_character_movement(
        &mut self,
        handle: u32,
        desired: [f32; 3],
        jump: bool,
        flying: bool,
    ) -> Result<(), NativeError> {
        if !desired.iter().all(|v| v.is_finite()) {
            return Err(NativeError::Bounds);
        }
        let entry = self.entry_mut(handle)?;
        entry.desired = desired;
        entry.jump_requested = jump;
        entry.flying = flying;
        Ok(())
    }

    /// `SetCharacterBuoyancy` (4428-4434): the attachment's buoyancy on the
    /// wearer, which `StepCharacter` scales gravity by
    /// (`Gravity.Z * (1f - rec.Buoyancy)`, 4118). The pin checks the value
    /// before the table, counts a non-finite one (`CountRejectedNonFinite`
    /// 2044-2045, called at 4430) and leaves the stored one — `store_buoyancy`'s
    /// law (`character.rs`, P3.13a1). This port refuses and leaves the stored
    /// one, and does not move that counter, as `set_character_movement`'s and
    /// `add_character`'s refusals do not either; `set_water_height` is the only
    /// refusal here that counts one (Q114), and docs/found/Q145.md records the
    /// gap. A handle the scene does not hold answers `Body`, as the pin's
    /// `TryGet` miss does.
    pub(crate) fn set_character_buoyancy(
        &mut self,
        handle: u32,
        buoyancy: f32,
    ) -> Result<(), NativeError> {
        if !buoyancy.is_finite() {
            return Err(NativeError::Bounds);
        }
        let entry = self.entry_mut(handle)?;
        entry.buoyancy = buoyancy;
        Ok(())
    }

    /// `ReGroundCharacter` (`JoltPhysicsBackend.cs` 3819-3838): snap the
    /// capsule to `position` and clear what the step carries, so a just-lifted
    /// avatar does not bring its accumulated fall speed into the next step.
    /// C#'s gate is the one `StepCharacter` runs under, so the write is atomic
    /// against the per-step controller update; this port takes `system_lock`
    /// for the same reason, and its callers must not hold it (the terrain
    /// pass below runs after `set_height_map`'s swap lock is released, as the
    /// backend's own gate is taken per write there too). C# checks the
    /// position before the table and counts a non-finite one; this port
    /// refuses it and leaves the character, and does not move that counter,
    /// as the character setters' refusals do not either (docs/found/Q145.md).
    /// The hover carry and rise C# zeroes here have no writer in this port
    /// (Q145), so there is nothing to zero.
    pub(crate) fn re_ground_character(
        &mut self,
        handle: u32,
        position: [f32; 3],
    ) -> Result<(), NativeError> {
        if !position.iter().all(|v| v.is_finite()) {
            return Err(NativeError::Bounds);
        }
        let entry = self.entry_mut(handle)?;
        let ch = entry.character;
        let _guard = system_lock();
        // SAFETY:
        // Ownership: `ch` is this entry's controller, alive until
        // `remove_character` or `Drop`; the setters write its position and
        // velocity.
        // Lifetime: `vec3(position)` and `zero_vec()` are temporaries Jolt
        // copies from.
        // Threading: this call holds `system_lock`, so no `Update2` or
        // destroy runs during the writes; callers must not hold it
        // themselves (the mutex is not reentrant).
        // Bounds: one controller and two finite vectors.
        unsafe {
            JPH_CharacterVirtual_SetPosition(ch, &vec3(position));
            JPH_CharacterVirtual_SetLinearVelocity(ch, &zero_vec());
        }
        entry.moved_velocity = [0.0; 3];
        entry.placed = true;
        Ok(())
    }

    /// `SetCharacterTransform` (`JoltPhysicsBackend.cs` 3795-3807): the
    /// position set, which the actor's `Position` setter
    /// (`JoltCharacter.cs` 281-293, the teleport or direct set ScenePresence
    /// writes) forwards while the character is valid. The pin checks the
    /// position finite and the orientation usable (`IsFinite`/`IsUsable`
    /// 2033-2041) before it takes the table and counts a refused one
    /// (`CountRejectedNonFinite` 2044-2045, called at 3797); this port refuses
    /// it with `Bounds` and leaves the character, and does not move that
    /// counter, as the character setters' refusals do not either
    /// (docs/found/Q145.md). A handle the scene does not hold answers `Body`,
    /// as the pin's `TryGet` miss does.
    ///
    /// Under the gate `StepCharacter` runs under — this port's `system_lock`,
    /// for the reason [`Self::re_ground_character`] states — a record with a
    /// live controller takes the position and the rotation and is marked
    /// `Placed`, so the next step reads the placed set-out (4287-4292) and
    /// `SetClear` (4335-4343). The setter writes no velocity: a position set
    /// carries the velocity the character had, and the un-bury that clears it
    /// is [`Self::re_ground_character`].
    pub(crate) fn set_character_transform(
        &mut self,
        handle: u32,
        position: [f32; 3],
        orientation: [f32; 4],
    ) -> Result<(), NativeError> {
        if !position.iter().all(|v| v.is_finite()) || !usable_orientation(orientation) {
            return Err(NativeError::Bounds);
        }
        let entry = self.entry_mut(handle)?;
        let ch = entry.character;
        let _guard = system_lock();
        // SAFETY:
        // Ownership: `ch` is this entry's controller, alive until
        // `remove_character` or `Drop`; the setters write its pose.
        // Lifetime: `vec3(position)` and `quat(orientation)` are temporaries
        // Jolt copies from.
        // Threading: this call holds `system_lock`, so no `Update2` or
        // destroy runs during the writes; callers must not hold it themselves
        // (the mutex is not reentrant).
        // Bounds: one controller and two finite, usable vectors.
        unsafe {
            JPH_CharacterVirtual_SetPosition(ch, &vec3(position));
            JPH_CharacterVirtual_SetRotation(ch, &quat(orientation));
        }
        entry.placed = true;
        Ok(())
    }

    /// `SetCharacterMass` (3904-3912): the record's own mass, which
    /// `StepCharacter` hands the controller at its next step
    /// (`rec.Flying ? FlyingCharacterMass : rec.Mass`, 4260-4262). The pin
    /// checks the value before the table, counts a non-finite or a
    /// non-positive one (`CountRejectedNonFinite`, called at 3906) and leaves
    /// the stored mass; the controller's own mass is not written here, so a
    /// size change whose supporting radius does not move leaves the controller
    /// carrying the old mass until its next step — `avatar-size.txt`'s
    /// `radius-kept` case records exactly that. This port refuses and leaves
    /// the stored one, and does not move that counter, as
    /// `set_character_movement`'s and `set_character_buoyancy`'s refusals do
    /// not either (docs/found/Q145.md). A handle the scene does not hold
    /// answers `Body`, as the pin's `TryGet` miss does.
    pub(crate) fn set_character_mass(&mut self, handle: u32, mass: f32) -> Result<(), NativeError> {
        // The pin's guard, verbatim at 3906: `!float.IsFinite(mass) ||
        // !(mass > 0f)`. The first arm refuses a NaN and both infinities;
        // the second refuses a zero and every negative — `!(mass > 0f)` is
        // true for all of them, and for a NaN too, which the first arm has
        // already caught. The port's two arms refuse exactly that set.
        if !mass.is_finite() || mass <= 0.0 {
            return Err(NativeError::Bounds);
        }
        let entry = self.entry_mut(handle)?;
        entry.mass = mass;
        Ok(())
    }

    /// `SetCharacterShape` (3867-3902): the avatar's new capsule, on its live
    /// controller and on its query marker. The pin checks both floats before
    /// the table and counts a non-finite one (3869); this port refuses and
    /// leaves the character alone, and does not move that counter, as the
    /// character setters' refusals do not either (docs/found/Q145.md).
    ///
    /// Under the locks the pin takes (3870-3871: `_characterGate` inside
    /// `_simLock`, because `CharacterVirtual::SetShape` draws on the
    /// joltc TempAllocator at `joltc.cpp:8223`) this port takes
    /// `system_lock`, the one lock its whole native surface is under. The
    /// swap runs at [`CHARACTER_SHAPE_MAX_PENETRATION_DEPTH`], the pin's
    /// `float.MaxValue` (3862): at that depth Jolt exchanges the shape and
    /// touches no allocator (CharacterVirtual.cpp:1550 at v5.6.0), which is
    /// what lets the call run off the step thread at all.
    ///
    /// On a swap the old shape pair leaves and the record's copies, the
    /// stand half and the marker's shape take the new ones (3884-3889) — the
    /// marker keeps its body id, so a query finds the avatar at its new size
    /// and no longer at its old one. A radius that moved rebuilds the
    /// controller, because `CharacterVirtual` takes its supporting volume only
    /// at creation (3893-3894). On a refused swap the pin disposes the pair it
    /// built and keeps the old shape (3896-3900); so does this port, and it
    /// answers `Ok` as the pin's `void` does.
    ///
    /// The caller must not hold `system_lock` (the mutex is not reentrant).
    pub(crate) fn set_character_shape(
        &mut self,
        handle: u32,
        half_height: f32,
        radius: f32,
    ) -> Result<(), NativeError> {
        if !half_height.is_finite() || !radius.is_finite() {
            return Err(NativeError::Bounds);
        }
        let index = self
            .characters
            .iter()
            .position(|entry| entry.handle == handle)
            .ok_or(NativeError::Body)?;
        let _guard = system_lock();
        // SAFETY:
        // Ownership: `cook_standing_capsule` hands the pair over on its one
        // success path and destroys both on every failure path of its own.
        // This block only cooks and swaps; the pair it returns is the caller's
        // from here, and the pair a refused swap built is destroyed below.
        // Lifetime: `half_height` and `radius` are copied floats. The
        // controller holds the wrapper by native reference from the swap on,
        // and the entry and the marker body keep it alive until
        // `remove_character`.
        // Threading: this call holds `system_lock`, so no `Update2`, no other
        // character phase and no destroy runs during the swap; callers must
        // not hold it themselves (the mutex is not reentrant).
        // Bounds: two finite floats under the pin's 0.01 floor; one
        // controller, one shape and one layer each, all of this scene's, and
        // `LAYER_AVATAR` is one of the ten configured.
        let (wrapper, inner, swapped) = unsafe {
            let (wrapper, inner) = cook_standing_capsule(half_height, radius)?;
            let swapped = JPH_CharacterVirtual_SetShape(
                self.characters[index].character,
                wrapper.cast_const(),
                CHARACTER_SHAPE_MAX_PENETRATION_DEPTH,
                LAYER_AVATAR,
                self.system,
                std::ptr::null(),
                std::ptr::null(),
            );
            (wrapper, inner, swapped)
        };
        if !swapped {
            // SAFETY: the refused swap's pair is this block's alone — the
            // entry still holds its own, untouched, exactly as 3896-3900
            // leaves it. Ownership, lifetime, threading and bounds are as in
            // the block above, and neither destroy runs twice.
            unsafe {
                JPH_Shape_Destroy(wrapper);
                JPH_Shape_Destroy(inner);
            }
            return Ok(());
        }
        let entry = &mut self.characters[index];
        // SAFETY: the entry's own pair leaves here and the new one takes its
        // place, so each of the four is destroyed exactly once — the old two
        // by this call, the new two by `remove_character` or `Drop`. Ownership,
        // lifetime, threading and bounds are as in the block above.
        unsafe {
            JPH_Shape_Destroy(entry.wrapper);
            JPH_Shape_Destroy(entry.inner);
            entry.wrapper = wrapper;
            entry.inner = inner;
        }
        entry.capsule_half_height = half_height;
        entry.capsule_radius = radius;
        // `JoltCharacter.StandHalf` (90) is the actor's own sum of the two
        // fields the setter just wrote (399), and the terrain-edit lift reads
        // it (`ReGroundAvatarsOnTerrainChange`, `JoltScene.cs` 3672-3689).
        entry.stand_half = half_height + radius;
        // The query marker carries the capsule too (3890-3892): queries find
        // the avatar at its new size. The body id does not change, so the old
        // shape is gone from it rather than joined by a new one.
        if entry.marker != 0 {
            // SAFETY: the marker body is this scene's, created by
            // `add_character` (3091-3097) and destroyed by `remove_character`,
            // and the id is one of its own or zero, which the test excludes.
            // `wrapper` is the shape the entry now owns and the body
            // native-references, as at creation; `false` is the pin's
            // `updateMassProperties` and `DontActivate` its activation.
            // Ownership, lifetime, threading and bounds are as in the block
            // above.
            unsafe {
                JPH_BodyInterface_SetShape(
                    self.bodies,
                    entry.marker,
                    wrapper.cast_const(),
                    false,
                    JPH_Activation_DontActivate,
                );
            }
        }
        if at_least(0.01, radius) != entry.support_radius {
            Self::replace_character_for_support_radius(entry, &self.settings, self.system);
        }
        Ok(())
    }

    /// `ReplaceCharacterForSupportRadius` (3917-3932): build the avatar's
    /// controller again from the record's current state, over the supporting
    /// plane its present radius gives. The new one is made before the old is
    /// let go, so a failure leaves the avatar as it was; the pin's own failure
    /// path is a throw out of `new CharacterVirtual` inside a `lock`, which
    /// would leave the record's controller pointing at a shape pair the swap
    /// had already replaced. This port keeps the old controller instead — it
    /// now carries the new shape, so nothing leaks and `remove_character`
    /// still destroys all of it — and answers nothing, as the pin's method is
    /// `void`. **D257** records the divergence and why the port cannot throw;
    /// docs/found/Q151.md carries it beside the row's measurements.
    ///
    /// The avatar-vs-avatar registry and `WireCharacter`'s contact handlers
    /// have no writer in this port (the module note), so there is nothing to
    /// remove and nothing to re-wire. The caller holds `system_lock`.
    fn replace_character_for_support_radius(
        entry: &mut CharacterEntry,
        scene: &super::SceneSettings,
        system: *mut JPH_PhysicsSystem,
    ) {
        let old = entry.character;
        let mut position = zero_vec();
        let mut rotation = identity_quat();
        let mut velocity = zero_vec();
        // SAFETY:
        // Ownership: `old` is this entry's controller and is destroyed below;
        // the replacement takes its place in the entry, whose destroys are
        // `remove_character` and `Drop`.
        // Lifetime: the three getters copy out; nothing stored points at the
        // temporaries.
        // Threading: the caller holds `system_lock`, so no step or destroy
        // runs between the reads and the create.
        // Bounds: one controller, one vector and one quaternion each.
        unsafe {
            JPH_CharacterVirtual_GetPosition(old, &mut position);
            JPH_CharacterVirtual_GetRotation(old, &mut rotation);
            JPH_CharacterVirtual_GetLinearVelocity(old, &mut velocity);
        }
        let mut settings = character_settings_for(
            entry.capsule_radius,
            entry.max_slope_angle,
            entry.mass,
            entry.push_strength,
            scene,
        );
        settings.base.shape = entry.wrapper.cast_const();
        // SAFETY:
        // Ownership: the controller this returns is the replacement and
        // nothing else takes it — on null the caller leaves `old` in the entry
        // and destroys nothing here; below, the replacement is stored in the
        // entry and `old` is destroyed once, after it is fully wired.
        // Lifetime: `settings` is a local the create copies out of, including
        // the `base.shape` pointer, which is `entry.wrapper` — the shape the
        // entry owns and the marker body native-references, so it outlives the
        // new controller. `position`, `rotation` and `user_data` are copied
        // values.
        // Threading: the caller holds `system_lock`, so no `Update2`, no step
        // and no destroy runs during the create; callers must not hold it
        // themselves (the mutex is not reentrant).
        // Bounds: one controller, one scene, one shape each, all of this
        // scene's; the settings come from `character_settings_for`, which
        // applies the pin's own 0.01 floor and the scene's layer mask.
        let replacement = unsafe {
            JPH_CharacterVirtual_Create(
                &settings,
                &position,
                &rotation,
                u64::from(entry.user_data),
                system,
            )
        };
        if replacement.is_null() {
            return;
        }
        // SAFETY:
        // Ownership: the replacement was created here and the entry takes it;
        // `old` is destroyed once, after the replacement is fully wired, in
        // the pin's order (3927-3929).
        // Lifetime: `settings` is a local the create copies out of; the shape
        // it points at is `entry.wrapper`, which outlives the call.
        // Threading: the caller holds `system_lock`.
        // Bounds: one controller, one slope angle, one user data and one
        // vector.
        unsafe {
            JPH_CharacterBase_SetMaxSlopeAngle(base(replacement), entry.max_slope_angle);
            JPH_CharacterVirtual_SetUserData(replacement, u64::from(entry.user_data));
            JPH_CharacterVirtual_SetLinearVelocity(replacement, &velocity);
            JPH_CharacterBase_Destroy(base(old));
        }
        entry.character = replacement;
        entry.support_radius = at_least(0.01, entry.capsule_radius);
    }

    /// `ReGroundAvatarsOnTerrainChange` (`JoltScene.cs` 3672-3689): after a
    /// terrain edit, lift every avatar now below the new surface onto it.
    /// The decision is `TryComputeUnbury`'s (3629-3633) over the just-cooked
    /// field, and the write is `ReGroundCharacter`'s. Flying avatars are
    /// lifted too — a buried flyer cannot rise through the solid heightfield
    /// above it (3669-3670) — and the pass only lifts: a lowered terrain
    /// leaves an avatar above the surface, to settle by normal gravity
    /// (3605-3607). Callers must not hold `system_lock`: the pose snapshot
    /// takes it, and each write takes it again through
    /// [`Self::re_ground_character`], as the backend's gate does per write.
    pub(crate) fn re_ground_on_terrain_change(&mut self) {
        // The snapshot C# takes under `_avatars` before it writes any of
        // them (3674-3675), with the seat each buried avatar would take:
        // the pose is a native read, so it runs under the lock, and the
        // field the seat reads is retained scene state.
        let seats: Vec<(u32, [f32; 3])> = {
            let _guard = system_lock();
            self.characters
                .iter()
                .filter_map(|entry| {
                    let position = position_of(entry.character);
                    let terrain_z = self.terrain_height_at(position[0], position[1]);
                    // The feet offset: the `AddAvatar` parameter
                    // (`JoltScene.cs` 1053) has no writer in this port. The
                    // harness's own avatars carry zero (Harness.cs 614),
                    // which is what the seat formula here uses; the
                    // production seam carries the real gap when the region
                    // path to a character is wired (docs/found/Q147.md).
                    crate::character::try_compute_unbury(
                        position[2],
                        terrain_z,
                        entry.stand_half,
                        0.0,
                        crate::character::TERRAIN_UNBURY_EPS,
                    )
                    .map(|seat| (entry.handle, [position[0], position[1], seat]))
                })
                .collect()
        };
        for (handle, seat) in seats {
            // The write cannot refuse on a seat this port computed: the
            // field is finite (the swap cooked it), the stand half is finite
            // (`add_character` refused a non-finite descriptor) and the pose
            // came from the controller.
            let _ = self.re_ground_character(handle, seat);
        }
    }

    /// `RemoveCharacter` (3760): the list entry leaves, then the marker body
    /// (it native-refs the shared wrapper), then the controller (it holds a
    /// ref to the system), then the two shapes. The avatar-vs-avatar registry
    /// and the contact rows' bookkeeping go with their rows.
    pub(crate) fn remove_character(&mut self, handle: u32) -> Result<(), NativeError> {
        let index = self
            .characters
            .iter()
            .position(|entry| entry.handle == handle)
            .ok_or(NativeError::Body)?;
        let entry = self.characters.remove(index);
        let _guard = system_lock();
        // SAFETY:
        // Ownership: the entry left `characters`; this is the one destroy of
        // its marker body, controller and both shapes. The marker body is
        // destroyed first because it native-references the wrapper, and the
        // controller before the shapes because it holds a reference to the
        // system.
        // Lifetime: `bodies` and `system` live until `Drop`, which is after
        // this call.
        // Threading: the caller is the physics thread and holds
        // `system_lock`.
        // Bounds: the ids are ones this scene created.
        unsafe {
            if entry.marker != 0 {
                JPH_BodyInterface_RemoveAndDestroyBody(self.bodies, entry.marker);
            }
            JPH_CharacterBase_Destroy(base(entry.character));
            JPH_Shape_Destroy(entry.wrapper);
            JPH_Shape_Destroy(entry.inner);
        }
        if entry.marker != 0 {
            self.release_handle(entry.marker);
            // Q162 (P3.20c): the marker's record dies with the body, as
            // `RemoveBody` removes one (`JoltPhysicsBackend.cs` 2241, Pin9),
            // so a recycled id never inherits the marker flag.
            if let Some(law) = self.sink.law() {
                law.retire_stamp(entry.marker);
            }
        }
        self.char_slots.remove(handle);
        self.note(format!("RemoveCharacter handle={handle}"));
        Ok(())
    }

    /// Test read-out: the `ExtendedUpdateSettings` the last step handed
    /// `CharacterVirtual.ExtendedUpdate` for this character (4250-4264), or
    /// `None` when the scene holds no such character or it has not stepped
    /// yet. The pin keeps no copy of them — `ext` is a local at 4250 and its
    /// one per-step event carries no setting — so this is the only way a
    /// recording's `ext_*` fields can be met by what the port really passes
    /// instead of by a second derivation of 4249 in the test.
    #[cfg(test)]
    pub(crate) fn read_character_extended_update(
        &self,
        handle: u32,
    ) -> Option<JPH_ExtendedUpdateSettings> {
        let _guard = system_lock();
        self.characters
            .iter()
            .find(|entry| entry.handle == handle)
            .and_then(|entry| entry.last_extended)
    }

    /// Test read-out: the movement intent the record holds for this character
    /// and the two flags that went with it (5550-5554), or `None` when the
    /// scene holds no such character. Q574's guard recording compares the three
    /// fields `SetCharacterMovement` (3954-3966) writes against this, so a
    /// refusal is met by what the port really stored and not by a second copy
    /// of the check inside the test.
    #[cfg(test)]
    pub(crate) fn read_character_desired(&self, handle: u32) -> Option<([f32; 3], bool, bool)> {
        let _guard = system_lock();
        self.characters
            .iter()
            .find(|entry| entry.handle == handle)
            .map(|entry| (entry.desired, entry.jump_requested, entry.flying))
    }

    /// Test read-out: the controller's mass (4260-4262's `ch.Mass`), the
    /// record's own `Mass` and its `Flying` flag, or `None` when the scene
    /// holds no such character. The pin's probe reflects the same three off
    /// the record and the controller (`avatar-mass.txt`), so this is the only
    /// way the recording's `mass_after`, `rec_mass` and `rec_flying` lines can
    /// be met by what the port really carries instead of by a second
    /// derivation of 4260 inside the test.
    #[cfg(test)]
    pub(crate) fn read_character_mass(&self, handle: u32) -> Option<(f32, f32, bool)> {
        let _guard = system_lock();
        self.characters
            .iter()
            .find(|entry| entry.handle == handle)
            .map(|entry| {
                // SAFETY:
                // Ownership: `entry.character` was created by `add_character`
                // and is destroyed by `remove_character` or `Drop`; nothing
                // else touches it between two steps.
                // Lifetime: the getter copies a float out; no pointer escapes.
                // Threading: the caller holds `system_lock`, so no step runs
                // during the read.
                // Bounds: one controller of this scene.
                let mass = unsafe { JPH_CharacterVirtual_GetMass(entry.character) };
                (mass, entry.mass, entry.flying)
            })
    }

    /// Test read-out: the controller's max-slope cosine and its max
    /// strength — the two settings `MakeCharacterSettings` (3172) writes from
    /// the tuning it is handed (`MaxSlopeAngle` at 3178, `MaxStrength` as
    /// `MathF.Max(0f, pushStrength) * PushStrengthBaseNewtons` at 3180, over
    /// the 100 N at 714), and the two `ReplaceCharacterForSupportRadius`
    /// (3917-3932) re-derives from the record's own copies at 3920 and
    /// re-writes on the replacement at 3923 — or `None` when the scene holds
    /// no such character. The recording's size cases read no slope or
    /// strength line, so this is the only read-out of what a rebuild carries.
    #[cfg(test)]
    pub(crate) fn read_character_tuning(&self, handle: u32) -> Option<(f32, f32)> {
        let _guard = system_lock();
        self.characters
            .iter()
            .find(|entry| entry.handle == handle)
            .map(|entry| {
                // SAFETY:
                // Ownership: `entry.character` was created by `add_character`
                // or by `replace_character_for_support_radius` and is
                // destroyed by `remove_character`, by a further rebuild, or
                // by `Drop`; nothing else touches it between two steps.
                // Lifetime: the two getters copy a float out; no pointer
                // escapes.
                // Threading: the caller holds `system_lock`, so no step or
                // rebuild runs during the read.
                // Bounds: one controller of this scene.
                unsafe {
                    let cos_slope = JPH_CharacterBase_GetCosMaxSlopeAngle(base(entry.character));
                    let strength = JPH_CharacterVirtual_GetMaxStrength(entry.character);
                    (cos_slope, strength)
                }
            })
    }

    /// Test read-out: the record's and the controller's shape state for one
    /// character, or `None` when the scene holds no such character. The pin's
    /// size probe reflects the same fields off the record and the controller
    /// (`avatar-size.txt`), so the recording's `before_*` and `after_*` lines
    /// compare against what the port really carries — the two capsule fields,
    /// the supporting radius, both masses, the stand half, the marker's body
    /// and handle, the controller's id and the supporting plane it was built
    /// over — instead of against a second derivation of 3867-3902 inside the
    /// test.
    #[cfg(test)]
    pub(crate) fn read_character_shape(&self, handle: u32) -> Option<SceneCharacterShape> {
        let _guard = system_lock();
        self.characters
            .iter()
            .find(|entry| entry.handle == handle)
            .map(|entry| {
                // SAFETY:
                // Ownership: `entry.character` was created by `add_character`
                // or by `replace_character_for_support_radius` and is
                // destroyed by `remove_character`, by a further rebuild, or by
                // `Drop`; nothing else touches it between two steps.
                // Lifetime: the four getters copy out; the plane is a local
                // the struct copies a float from, so no pointer escapes.
                // Threading: the caller holds `system_lock`, so no step or
                // rebuild runs during the read.
                // Bounds: one controller, one plane of three floats and one
                // id, all of this scene's.
                unsafe {
                    let controller_mass = JPH_CharacterVirtual_GetMass(entry.character);
                    let controller_id = JPH_CharacterVirtual_GetID(entry.character);
                    let mut plane = JPH_Plane {
                        normal: zero_vec(),
                        distance: 0.0,
                    };
                    JPH_CharacterBase_GetSupportingVolume(base(entry.character), &mut plane);
                    SceneCharacterShape {
                        capsule_half_height: entry.capsule_half_height,
                        capsule_radius: entry.capsule_radius,
                        support_radius: entry.support_radius,
                        mass: entry.mass,
                        controller_mass,
                        stand_half: entry.stand_half,
                        marker_body: entry.marker,
                        marker_handle: entry.marker_handle,
                        user_data: entry.user_data,
                        controller_id,
                        support_plane_distance: plane.distance,
                    }
                }
            })
    }

    /// Test read-out: the controller's pose and its raw ground id for one
    /// character, or `None` when the scene holds no such character. Q150's
    /// position probe reflects the same fields off the pin's controller
    /// (`avatar-position.txt`), so the recording's transform writes, its
    /// carried and cleared velocities and its ground comparisons read back
    /// through the getters below instead of through a second derivation of
    /// 3795-3807 and 3819-3839 inside the test.
    #[cfg(test)]
    pub(crate) fn read_character_pose(&self, handle: u32) -> Option<PoseReadout> {
        let _guard = system_lock();
        self.characters
            .iter()
            .find(|entry| entry.handle == handle)
            .map(|entry| {
                // SAFETY:
                // Ownership: `entry.character` was created by `add_character`
                // and is destroyed by `remove_character` or by `Drop`; nothing
                // else touches it between two steps.
                // Lifetime: the getters copy out into locals; no pointer
                // escapes.
                // Threading: this call holds `system_lock`, so no step or
                // destroy runs during the read.
                // Bounds: one controller, two vectors, one quaternion and one
                // id, all of this scene's.
                unsafe {
                    let mut position = zero_vec();
                    let mut rotation = identity_quat();
                    let mut velocity = zero_vec();
                    JPH_CharacterVirtual_GetPosition(entry.character, &mut position);
                    JPH_CharacterVirtual_GetRotation(entry.character, &mut rotation);
                    JPH_CharacterVirtual_GetLinearVelocity(entry.character, &mut velocity);
                    let ground = JPH_CharacterBase_GetGroundBodyId(base(entry.character));
                    PoseReadout {
                        position: arr3(position),
                        rotation: [rotation.x, rotation.y, rotation.z, rotation.w],
                        linear_velocity: arr3(velocity),
                        // Raw, as the pin's trace and state name it: the
                        // invalid id (u32::MAX) when the controller has
                        // touched no ground.
                        ground,
                    }
                }
            })
    }

    /// The drain's readout (4079) for every character, in step order.
    pub(crate) fn character_states(&self) -> Result<Vec<SceneCharacterState>, NativeError> {
        let _guard = system_lock();
        let mut out = Vec::with_capacity(self.characters.len());
        for entry in &self.characters {
            // SAFETY:
            // Ownership: `entry.character` and `entry.marker` were created by
            // `add_character` and are destroyed by `remove_character` or
            // `Drop`; nothing else touches them between two steps.
            // Lifetime: the out-params are locals; the getters copy out.
            // Threading: the physics thread holds `system_lock`, so no
            // `Update2` runs during the reads.
            // Bounds: one controller and one body id from this system; the
            // handle map lookup is a `BTreeMap` get.
            unsafe {
                let mut position = zero_vec();
                let mut normal = zero_vec();
                JPH_CharacterVirtual_GetPosition(entry.character, &mut position);
                JPH_CharacterBase_GetGroundNormal(base(entry.character), &mut normal);
                let ground = JPH_CharacterBase_GetGroundBodyId(base(entry.character));
                let ground_state = JPH_CharacterBase_GetGroundState(base(entry.character));
                let supported = JPH_CharacterBase_IsSupported(base(entry.character));
                let mut marker = zero_vec();
                if entry.marker != 0 {
                    JPH_BodyInterface_GetPosition(self.bodies, entry.marker, &mut marker);
                }
                let active = JPH_PhysicsSystem_GetNumActiveBodies(self.system, JPH_BodyType_Rigid);
                out.push(SceneCharacterState {
                    position: arr3(position),
                    linear_velocity: entry.moved_velocity,
                    asked_velocity: entry.step_velocity,
                    ground: self.handles.get(&ground).copied().unwrap_or(0),
                    // The pin reports false with no ground record (4091-4092:
                    // `groundRec != null && …`); an airborne character's ground
                    // id is the invalid body, which equals an unset `terrain_body`
                    // in a scene with no terrain yet.
                    ground_is_terrain: ground != INVALID_BODY && ground == self.terrain_body,
                    supported,
                    sliding: ground_state == JPH_GroundState_OnSteepGround,
                    ground_normal: arr3(normal),
                    ground_state: ground_state as u8,
                    marker: arr3(marker),
                    marker_handle: entry.marker_handle,
                    marker_body: entry.marker,
                    active,
                    placed: entry.placed,
                    user_data: entry.user_data,
                });
            }
        }
        Ok(out)
    }

    /// The Step phase 1 (5131-5147): step every controller, sync its marker
    /// to the just-stepped pose, and forget the removed bodies. The caller
    /// holds `system_lock` for the phase and the `Update2` after it:
    /// `ExtendedUpdate` does not draw on the scene's `TempAllocator` — joltc's
    /// character calls draw on the process-global `s_TempAllocator`
    /// (joltc.cpp 8745, 8761) while `Update2` draws on the scene's. The lock
    /// is what makes the global safe: every Jolt entry point in this repo
    /// runs under it, so no two calls ever share the allocator.
    pub(crate) fn step_characters(&mut self, dt: f32) {
        for index in 0..self.characters.len() {
            self.step_character(index, dt);
            let Some(entry) = self.characters.get(index) else {
                continue;
            };
            if entry.marker != 0 {
                // SAFETY:
                // Ownership: `entry.marker` and `entry.character` are this
                // scene's; the sync reads the controller and writes the body
                // pose.
                // Lifetime: `position` and `rotation` are locals Jolt copies
                // from.
                // Threading: the caller holds `system_lock`; the marker is
                // DontActivate, so it stays out of the active set.
                // Bounds: one body id from this system.
                unsafe {
                    let mut position = zero_vec();
                    let mut rotation = identity_quat();
                    JPH_CharacterVirtual_GetPosition(entry.character, &mut position);
                    JPH_CharacterVirtual_GetRotation(entry.character, &mut rotation);
                    JPH_BodyInterface_SetPositionAndRotation(
                        self.bodies,
                        entry.marker,
                        &position,
                        &rotation,
                        JPH_Activation_DontActivate,
                    );
                }
            }
        }
        self.removed_ids.clear();
    }

    /// `LooseObjectInStep` (3255-3281): whether a loose object — a dynamic
    /// body other than the character's own ground — lies in the box the
    /// avatar's feet sweep this step, below its step height: the level
    /// velocity's reach plus Jolt's 0.1 m predictive contact distance, the
    /// capsule's radius around it, and the step height tall, lifted 0.05 m
    /// off the feet. The step-up gate at 4246 reads it: an avatar whose feet
    /// path holds a loose object does not step up onto it — the comment at
    /// 4242-4245 names the three-times-speed flip-over a step-up onto a light
    /// box caused — it pushes it instead. The push and the move-out are the
    /// contact row's mechanism (P3.14c, Q149); until that row lands, the
    /// gate's answer decides `WalkStairsStepUp` and nothing else.
    ///
    /// The ground exclusion (3273: a found body that is the character's own
    /// ground is skipped) is defensive here as it is there: the sweep's floor
    /// is 0.05 m above the feet and a body the avatar stands on has its top
    /// at the feet, so no ground body reaches the sweep. The layer is checked
    /// twice as the pin checks it twice — the collector's filter is the live
    /// one, and a held body's native layer is its record's layer
    /// (`note_sensor_destroyed`'s note) — so the loop reads the motion the
    /// held record carries and skips the ground.
    fn loose_object_in_step(&self, index: usize, velocity: [f32; 3], dt: f32) -> bool {
        let entry = &self.characters[index];
        let ch = entry.character;
        // `level` zeroes the vertical lane (3257): a falling or climbing
        // avatar's vertical motion never reaches the sweep.
        let level = [velocity[0], velocity[1], 0.0];
        let speed = length(level);
        // SAFETY:
        // Ownership: `ch` is this entry's controller, alive until
        // `remove_character` or `Drop`; the read touches no other state.
        // Lifetime: the getter copies one enum out; no pointer escapes.
        // Threading: the caller holds `system_lock`, so no step runs during
        // the reads.
        // Bounds: one controller of this scene.
        let ground_state = unsafe { JPH_CharacterBase_GetGroundState(base(ch)) };
        if entry.flying || speed < 0.01 || ground_state != JPH_GroundState_OnGround {
            return false;
        }
        let dir = [level[0] / speed, level[1] / speed, 0.0];
        let reach = speed * dt + 0.1;
        let pos = position_of(ch);
        let feet = pos[2] - entry.capsule_half_height - entry.capsule_radius;
        let r = entry.capsule_radius;
        let from = [pos[0], pos[1], 0.0];
        let to = [from[0] + dir[0] * reach, from[1] + dir[1] * reach, 0.0];
        let center = [
            (from[0] + to[0]) * 0.5,
            (from[1] + to[1]) * 0.5,
            feet + 0.05 + entry.step_height * 0.5,
        ];
        let half = [
            (to[0] - from[0]).abs() * 0.5 + r,
            (to[1] - from[1]).abs() * 0.5 + r,
            entry.step_height * 0.5,
        ];
        // `OverlapBox` (4776-4799) at the Dynamic filter. The identity
        // orientation the pin passes is usable (2037), and the centre and the
        // half-extents are finite whenever the controller's position and the
        // velocity are: the create refuses a non-finite descriptor and
        // `set_character_movement` refuses a non-finite intent, and the pushes
        // fold into finite velocities. The sweep answers empty on a
        // non-finite input, as the pin's guard does.
        let found = loose_object_sweep(self.system, center, half);
        // SAFETY:
        // Ownership: `ch` is this entry's controller; the read touches no
        // other state.
        // Lifetime: the getter copies one id out.
        // Threading: the caller holds `system_lock`.
        // Bounds: one controller of this scene; one id the system issued.
        let ground = unsafe { JPH_CharacterBase_GetGroundBodyId(base(ch)) };
        for id in found {
            if id == ground {
                continue;
            }
            if self.find_held(id).is_some_and(|held| held.dynamic()) {
                return true;
            }
        }
        false
    }

    /// Test read-out: the step-up gate's verdict for one character at an
    /// explicit velocity and dt, without stepping (3255-3281, the call the
    /// step makes at 4246). The loose-gate probe's Rust half (`avatar-loose-
    /// gate.txt`) calls this between heartbeats and compares the verdict, and
    /// the controller state the gate read, against the pin's own
    /// `LooseObjectInStep` answers — the only way a recording of a private
    /// method's verdicts can be met by what the port really computes.
    #[cfg(test)]
    pub(crate) fn read_character_step_up_gate(
        &self,
        handle: u32,
        velocity: [f32; 3],
        dt: f32,
    ) -> Option<GateReadout> {
        let _guard = system_lock();
        let index = self
            .characters
            .iter()
            .position(|entry| entry.handle == handle)?;
        let entry = &self.characters[index];
        let ch = entry.character;
        // SAFETY:
        // Ownership: `ch` is this entry's controller, alive until
        // `remove_character` or `Drop`; the reads touch no other state.
        // Lifetime: the getters copy out; no pointer escapes.
        // Threading: this read-out holds `system_lock`, so no step runs
        // during the reads.
        // Bounds: one controller of this scene.
        let (position, ground_state, ground, supported) = unsafe {
            (
                position_of(ch),
                JPH_CharacterBase_GetGroundState(base(ch)),
                JPH_CharacterBase_GetGroundBodyId(base(ch)),
                JPH_CharacterBase_IsSupported(base(ch)),
            )
        };
        Some(GateReadout {
            verdict: self.loose_object_in_step(index, velocity, dt),
            position,
            ground_state: ground_state as u8,
            ground,
            supported,
        })
    }

    /// `StepCharacter` (4102), the walk branch and everything after it that
    /// the recordings can reach. The caller holds `system_lock`.
    fn step_character(&mut self, index: usize, dt: f32) {
        // The ground the avatar stands on was removed since its last step: it
        // still holds the removed body as its ground and finds no ground
        // velocity in it, so find the ground again, as after a teleport (4112).
        if !self.removed_ids.is_empty() {
            let character = self.characters[index].character;
            // SAFETY: `character` is this scene's controller, alive until
            // `remove_character` or `Drop`; the read touches no other state.
            // The caller holds `system_lock`, so no destroy runs concurrently.
            let ground = unsafe { JPH_CharacterBase_GetGroundBodyId(base(character)) };
            if ground != 0 && self.removed_ids.contains(&ground) {
                // SAFETY: `character` is this scene's controller; the refresh
                // reads the broadphase around it. The caller holds
                // `system_lock`; the layer is one of the ten configured.
                unsafe {
                    JPH_CharacterVirtual_RefreshContacts(
                        character,
                        LAYER_AVATAR,
                        self.system,
                        std::ptr::null(),
                        std::ptr::null(),
                    );
                }
            }
        }
        // Buoyancy scales gravity as it does on a prim (4118); with none
        // stored, `gz * 1` is `gz`.
        let gz = self.settings.gravity_z * (1.0 - self.characters[index].buoyancy);
        let push_cap = self.settings.avatar_push_max_speed;
        let push_recovery = self.settings.avatar_push_recovery;
        let entry = &mut self.characters[index];
        let ch = entry.character;

        let mut falling = false;
        let mut new_vel;
        if entry.flying {
            // Flying: full 3D control, ground gravity disabled (4148-4164).
            // The climb and descent are the controls' alone. The arrival
            // carry's read and fade go with their writer (the module note).
            // `forced` stays false: the force fields have no writer here.
            new_vel = entry.desired;
        } else {
            let mut ground_velocity = zero_vec();
            let on_walkable;
            let mut vz;
            // SAFETY:
            // Ownership: `ch` is this entry's controller, alive until
            // `remove_character` or `Drop`.
            // Lifetime: the out-params are locals; the getters copy out.
            // Threading: the caller holds `system_lock`.
            // Bounds: the calls take one controller and copy one vector each.
            unsafe {
                JPH_CharacterVirtual_UpdateGroundVelocity(ch);
                JPH_CharacterBase_GetGroundVelocity(base(ch), &mut ground_velocity);
                let state = JPH_CharacterBase_GetGroundState(base(ch));
                on_walkable = state == JPH_GroundState_OnGround;
                let mut linear = zero_vec();
                JPH_CharacterVirtual_GetLinearVelocity(ch, &mut linear);
                vz = linear.z;
                // On walkable ground and not moving up: adopt the ground's
                // vertical velocity (moving platform) rather than the
                // accumulated fall speed (4182-4183).
                if on_walkable && vz <= 0.0 {
                    vz = ground_velocity.z;
                }
                // Jump only from walkable ground (4186).
                if entry.jump_requested && on_walkable {
                    vz = entry.jump_speed;
                }
            }
            // The ground hold (4198): a supported avatar on a walkable slope
            // does not slide, so gravity is not accumulated while it holds.
            // The move below gets half a step of gravity now (4205) and the
            // other half after the move (4266-4273).
            let held_by_ground = on_walkable && !entry.jump_requested && gz <= 0.0;
            if !held_by_ground {
                vz += gz * dt * 0.5;
                falling = true;
            }
            // Horizontal = intent, plus the ground's horizontal velocity so
            // we ride a platform being pushed sideways (4212-4218). The
            // arrival carry's read and fade go with their writer (the module
            // note).
            let mut horiz = [entry.desired[0], entry.desired[1], 0.0];
            if on_walkable {
                horiz[0] += ground_velocity.x;
                horiz[1] += ground_velocity.y;
            }
            new_vel = [horiz[0], horiz[1], vz];
        }
        new_vel = apply_pushes(entry, new_vel, push_cap, push_recovery, dt);
        // Pushed up off the ground: from now it flies as a jump does, half a
        // step of gravity before the move (4231-4233).
        if !entry.flying && !falling && new_vel[2] > 0.0 {
            new_vel[2] += gz * dt * 0.5;
            falling = true;
        }
        let start_pos = position_of(ch);
        // SAFETY:
        // Ownership: `ch` is this entry's controller; the write sets the
        // velocity the extended update below moves it with.
        // Lifetime: `vec3(new_vel)` is a temporary Jolt copies from.
        // Threading: the caller holds `system_lock`.
        // Bounds: one finite vector.
        unsafe {
            JPH_CharacterVirtual_SetLinearVelocity(ch, &vec3(new_vel));
        }
        entry.step_velocity = new_vel;
        entry.jump_requested = false;
        // The Z-up remap of the stair settings (4242-4254), behind the
        // step-up gate (4246): `LooseAtSide` — no writer here yet, the
        // contact row writes it — and `LooseObjectInStep`'s sweep, which
        // Q148 wires: a dynamic box in the feet path turns the step-up off
        // and the avatar pushes it instead, the push being the contact row's
        // mechanism (P3.14c). The pin hands the flying
        // avatar the stick-to-floor sweep too (4249: `rec.Flying || gz < 0f`;
        // `hovering` has no writer here, so the pin's `!hovering` term is
        // always true). Jolt runs the sweep only when the character leaves
        // support without moving up (its `ExtendedUpdate`'s `ground_to_air`
        // gate), so a flyer that never touched the ground is unaffected by
        // it: a flyer 0.30 m above flat ground, inside the 0.45 m step-down,
        // does not move. The flying-side term's *pull* has no observable
        // effect in this port; its value is the one the test read-out below
        // returns, so a term wrong in any of the three ways the battery names
        // fails the recordings rather than passing beside them.
        //
        // The gate reads the record through the scene's own tables, so it
        // runs on the index while the entry borrow above has ended.
        let step_up =
            !self.characters[index].loose_at_side && !self.loose_object_in_step(index, new_vel, dt);
        let stick = self.characters[index].flying || gz < 0.0;
        let ext = extended_update(self.characters[index].step_height, step_up, stick);
        // What the controller is about to be handed, kept for the test
        // read-out: the very binding the call below passes. The pin builds
        // these settings as a local at 4250 and stores none, so without this
        // the recording's `ext_*` fields could only be met by a second
        // derivation of 4249 inside the test, and a production term wrong
        // there would be compared against that derivation and not against
        // the term.
        #[cfg(test)]
        {
            self.characters[index].last_extended = Some(ext);
        }
        // A flying avatar has no weight to give (4256-4262).
        let character_mass = if self.characters[index].flying {
            FLYING_CHARACTER_MASS
        } else {
            self.characters[index].mass
        };
        // SAFETY:
        // Ownership: `ch`, the settings struct and the body interface are
        // this scene's; `ExtendedUpdate` moves the controller and notes
        // contacts its (unwired) listener would receive.
        // Lifetime: `ext` is a local Jolt reads during the call.
        // Threading: the caller holds `system_lock`, which is the pool gate
        // rule the C# `Enter` marks. `ExtendedUpdate` draws on joltc's
        // process-global `s_TempAllocator` (joltc.cpp 8745, 8761), not the
        // scene's `TempAllocator` as `Update2` does, and every Jolt entry
        // point in this repo runs under this lock, so no two calls share the
        // global allocator. The layer is one of the ten configured; the
        // filters are null, as C# passes them.
        // Bounds: one controller, one finite `dt`, one vector.
        unsafe {
            if JPH_CharacterVirtual_GetMass(ch) != character_mass {
                JPH_CharacterVirtual_SetMass(ch, character_mass);
            }
            JPH_CharacterVirtual_ExtendedUpdate(
                ch,
                dt,
                &ext,
                LAYER_AVATAR,
                self.system,
                std::ptr::null(),
                std::ptr::null(),
            );
            // The second half of the step's gravity, while the character is
            // still in the air after the move (4266-4273).
            let mut late = 0.0;
            if falling && JPH_CharacterBase_GetGroundState(base(ch)) == JPH_GroundState_InAir {
                late = gz * dt * 0.5;
                let mut linear = zero_vec();
                JPH_CharacterVirtual_GetLinearVelocity(ch, &mut linear);
                // C# adds the vector `(0, 0, late)`: the horizontal
                // components are added as `+ 0.0`, which maps `-0.0` to
                // `+0.0`.
                linear.x += 0.0;
                linear.y += 0.0;
                linear.z += late;
                JPH_CharacterVirtual_SetLinearVelocity(ch, &linear);
            }
            // What the avatar reports is how it really moved this step, plus
            // the gravity it gained after the move, not the velocity it was
            // asked to move with (4275-4295).
            let end_pos = position_of(ch);
            let displacement = [
                end_pos[0] - start_pos[0],
                end_pos[1] - start_pos[1],
                end_pos[2] - start_pos[2],
            ];
            let mut moved = [
                displacement[0] / dt,
                displacement[1] / dt,
                displacement[2] / dt,
            ];
            let mut cleared = false;
            if self.characters[index].placed
                && length(displacement) > length(new_vel) * dt + PLACED_SET_OUT_SLACK
            {
                moved = [0.0; 3];
                let set_out = [
                    displacement[0] - new_vel[0] * dt,
                    displacement[1] - new_vel[1] * dt,
                    displacement[2] - new_vel[2] * dt,
                ];
                cleared = set_clear(ch, set_out);
            }
            self.characters[index].moved_velocity = [moved[0], moved[1], moved[2] + late];
            self.characters[index].placed = false;
            // Where it stands is found again where it was left, after a
            // set-out (4312-4318).
            if cleared {
                JPH_CharacterVirtual_RefreshContacts(
                    ch,
                    LAYER_AVATAR,
                    self.system,
                    std::ptr::null(),
                    std::ptr::null(),
                );
            }
        }
    }

    fn entry_mut(&mut self, handle: u32) -> Result<&mut CharacterEntry, NativeError> {
        self.characters
            .iter_mut()
            .find(|entry| entry.handle == handle)
            .ok_or(NativeError::Body)
    }

    /// The characters' markers count toward the body table, as the C#
    /// `_bodies` table counts the marker records.
    pub(crate) fn marker_count(&self) -> usize {
        self.characters
            .iter()
            .filter(|entry| entry.marker != 0)
            .count()
    }

    /// The bodies removed since the last character phase, for the ground
    /// guard's membership test (4112). The pin adds only while characters
    /// exist (2243: `if (_characterList.Count > 0)`) and reclaims the set
    /// once every avatar has been stepped (5145); this port mirrors both:
    /// `step_characters` clears at the end of the phase, so the set holds
    /// one phase's removals, the prim churn between two character phases.
    /// That churn is not a count the 256-character cap bounds, and the set
    /// is a working set reclaimed every phase rather than an admission
    /// bound: nothing admits or reports against it, so it carries no
    /// limit id.
    pub(crate) fn note_removed_body(&mut self, id: u32) {
        if !self.characters.is_empty() && id != INVALID_BODY {
            self.removed_ids.insert(id);
        }
    }
}

/// `ApplyPushes` (4031-4062): the pushes received since the last step folded
/// into the velocity this step moves with. Pushes may add speed up to the
/// cap, never past it, and never past the speed the avatar already had. With
/// no push ever sent (the push row), this returns the velocity it was given
/// and refills the allowance; the component adds still run, because `-0.0`
/// plus `+0.0` is `+0.0`.
fn apply_pushes(
    entry: &mut CharacterEntry,
    vel: [f32; 3],
    cap: f32,
    recovery: f32,
    dt: f32,
) -> [f32; 3] {
    // C# writes `!(cap > 0f)` (4034): a NaN cap takes this branch too.
    #[allow(clippy::neg_cmp_op_on_partial_ord)]
    if !(cap > 0.0) {
        entry.push = [0.0; 3];
        entry.pending_push = [0.0; 3];
        return vel;
    }
    entry.push_allowance = lesser(cap, entry.push_allowance + at_least(0.0, recovery) * dt);
    let before = if entry.flying {
        entry.push
    } else {
        [entry.push[0], entry.push[1], vel[2]]
    };
    let add = entry.pending_push;
    entry.pending_push = [0.0; 3];
    let mut after = [before[0] + add[0], before[1] + add[1], before[2] + add[2]];
    let limit = at_least(length(before), cap);
    if length_sq(after) > limit * limit {
        // The part of this step's pushes that takes the speed to the limit:
        // `|before + t add| = limit`.
        let a = length_sq(add);
        let b = 2.0 * dot(before, add);
        let c = length_sq(before) - limit * limit;
        let t = if a > 0.0 {
            // C# (4052): `(-b + MathF.Sqrt(MathF.Max(0f, b * b - 4f * a * c))) / (2f * a)` —
            // the square root takes the clamped discriminant only, not the
            // whole numerator.
            (-b + at_least(0.0, (b * b) - (4.0 * a * c)).sqrt()) / (2.0 * a)
        } else {
            0.0
        };
        let t = t.clamp(0.0, 1.0);
        after = [
            before[0] + add[0] * t,
            before[1] + add[1] * t,
            before[2] + add[2] * t,
        ];
    }
    if entry.flying {
        entry.push = after;
        return [vel[0] + after[0], vel[1] + after[1], vel[2] + after[2]];
    }
    entry.push = [after[0], after[1], 0.0];
    [vel[0] + after[0], vel[1] + after[1], after[2]]
}

/// The gate sweep's body cap: the pin's `stackalloc BodyId[8]` (3269) and
/// `CollectUniqueBodies`'s stop at the caller's buffer capacity
/// (4894-4912).
const GATE_SWEEP_CAP: usize = 8;

/// The gate sweep's collector: the distinct Dynamic-layer bodies of one
/// synchronous query, in first-hit order, capped at [`GATE_SWEEP_CAP`]. The
/// pin's query filter drops the other layers and this collector drops them
/// the same way; a body the scene does not hold cannot be found — every body
/// of this scene is in `prims` or `more_bodies`, and the terrain and the
/// markers are not on the Dynamic layer — so the cap keeps the pin's first
/// eight, in the pin's order.
struct GateHits {
    bodies: *mut JPH_BodyInterface,
    ids: Vec<u32>,
}

unsafe extern "C" fn gate_hit(
    context: *mut c_void,
    hit: *const oxijolt_sys::JPH_CollideShapeResult,
) -> f32 {
    // SAFETY: `loose_object_sweep` exclusively lends the stack collector for
    // this synchronous call on the owner thread. Jolt owns one valid result
    // and its live body ID for this callback. The no-lock interface belongs
    // to the same idle system.
    let (hits, id, layer) = unsafe {
        let hits = &mut *context.cast::<GateHits>();
        let id = (*hit).bodyID2;
        let layer = oxijolt_sys::JPH_BodyInterface_GetObjectLayer(hits.bodies, id);
        (hits, id, layer)
    };
    if hits.ids.len() < GATE_SWEEP_CAP && layer == LAYER_DYNAMIC && !hits.ids.contains(&id) {
        hits.ids.push(id);
    }
    if hits.ids.len() == GATE_SWEEP_CAP {
        -f32::MAX
    } else {
        f32::MAX
    }
}

/// The gate's `OverlapBox` query (4776-4799) at the Dynamic filter: the
/// distinct Dynamic-layer bodies overlapping the box at `center` with
/// `half` extents, in first-hit order, up to eight. Unlike
/// `overlap_dynamic_bodies` the extents are the caller's own — no wake
/// margin grows them — and the answer keeps first-hit order instead of
/// sorting, as `CollectUniqueBodies` does. The collision settings are Jolt's
/// own defaults, which are the pin's `DefaultCollideSettings` values
/// (4734-4745): the 1e-4 tolerances, the zero separation distance, the
/// active-edge and back-face modes. The orientation is the identity the pin
/// passes (3270), usable by construction (2037).
fn loose_object_sweep(
    system: *mut JPH_PhysicsSystem,
    center: [f32; 3],
    half: [f32; 3],
) -> Vec<u32> {
    if !center.iter().all(|n| n.is_finite()) || !half.iter().all(|n| n.is_finite()) {
        return Vec::new();
    }
    let mut transform = std::mem::MaybeUninit::uninit();
    let mut settings = std::mem::MaybeUninit::uninit();
    // SAFETY: this caller holds the system and owns the temporary shape
    // reference, released after the synchronous query. Jolt initializes both
    // local outputs. The owner thread runs between updates, and the query and
    // collector cannot outlive this call. The extents are the sweep's own
    // finite half-extents of a capsule geometry, the collector stores at most
    // the eight ids the pin's stack buffer holds, and the body interface is
    // the system's own no-lock one for this idle moment.
    unsafe {
        let shape = JPH_BoxShape_Create(&native_vec(half), convex_radius(half));
        if shape.is_null() {
            return Vec::new();
        }
        let mut hits = GateHits {
            bodies: JPH_PhysicsSystem_GetBodyInterfaceNoLock(system),
            ids: Vec::with_capacity(GATE_SWEEP_CAP),
        };
        JPH_RMat4_RotationTranslation(
            transform.as_mut_ptr(),
            &identity_quat(),
            &native_vec(center),
        );
        JPH_CollideShapeSettings_Init(settings.as_mut_ptr());
        JPH_NarrowPhaseQuery_CollideShape(
            JPH_PhysicsSystem_GetNarrowPhaseQuery(system),
            shape.cast(),
            &native_vec([1.0; 3]),
            transform.as_ptr(),
            settings.as_ptr(),
            &mut native_vec([0.0; 3]),
            Some(gate_hit),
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

/// `SetClear` (4335-4343): out sideways, left `SetOutClearance` further on,
/// clear of the face. Returns whether it was moved.
fn set_clear(ch: *mut JPH_CharacterVirtual, set_out: [f32; 3]) -> bool {
    let level = [set_out[0], set_out[1], 0.0];
    let across = length(level);
    // C# writes `!(across > PlacedSetOutSlack)` (4340).
    #[allow(clippy::neg_cmp_op_on_partial_ord)]
    if !(across > PLACED_SET_OUT_SLACK) {
        return false;
    }
    let scale = SET_OUT_CLEARANCE / across;
    // SAFETY:
    // Ownership: `ch` is the caller's controller; the setter writes its
    // position.
    // Lifetime: `position` is a local Jolt copies from.
    // Threading: the caller holds `system_lock`.
    // Bounds: one finite vector scaled by a positive quotient.
    unsafe {
        let mut position = zero_vec();
        JPH_CharacterVirtual_GetPosition(ch, &mut position);
        position.x += level[0] * scale;
        position.y += level[1] * scale;
        position.z += level[2] * scale;
        JPH_CharacterVirtual_SetPosition(ch, &position);
    }
    true
}

/// `IsUsable` (2038-2041): finite, and at least this long squared.
fn usable_orientation(q: [f32; 4]) -> bool {
    q.iter().all(|v| v.is_finite()) && dot4(q) >= MIN_QUATERNION_LENGTH_SQ
}

/// The controller as its base: the bindings keep `CharacterVirtual` and
/// `CharacterBase` as separate opaque types, as Jolt's C++ inheritance does.
fn base(ch: *mut JPH_CharacterVirtual) -> *mut JPH_CharacterBase {
    ch.cast()
}

/// `BuildStandingCapsule` (3744-3761): cook a Z-up standing capsule and return
/// both halves, `(wrapper, inner)`. Jolt's `CapsuleShape` axis is Y, so the
/// capsule is wrapped in a `RotatedTranslatedShape` rotated Y->Z
/// (`CapsuleYToZ`, 710); the wrapper holds a native reference to the inner and
/// the two are destroyed together, by `remove_character` or by the swap in
/// `set_character_shape`. Each axis takes the pin's `MathF.Max(0.01f, …)`
/// floor, which `add_character` (3042) and `SetCharacterShape` (3876) both
/// reach through here.
///
/// A null from any of the three calls is the cook refusal `RequireCooked`
/// answers, and the inner capsule leaves with it — the pin's `catch` at
/// 3757-3760 disposes the capsule and rethrows, and the binding turns the
/// throw into the same refusal.
///
/// The caller holds `system_lock`, so no `Update2` or destroy runs during the
/// cook, and the returned pair is the caller's to destroy exactly once.
///
/// SAFETY:
/// Ownership: the three creates hand over ownership of what they return; every
/// early return below destroys what it already holds and returns nothing, and
/// the one success path returns both pointers to the caller, which stores them
/// in a `CharacterEntry` whose destroys are `remove_character` and `Drop`.
/// Lifetime: `zero_vec()` and `quarter_turn_x()` are temporaries the settings
/// constructor copies from before returning; nothing stored points at them.
/// Threading: the caller is the physics thread and holds `system_lock`.
/// Bounds: two finite floats, each clamped; at most one capsule, one settings
/// and one wrapper are alive from this call.
pub(crate) unsafe fn cook_standing_capsule(
    half_height: f32,
    radius: f32,
) -> Result<(*mut JPH_Shape, *mut JPH_Shape), NativeError> {
    let capsule = JPH_CapsuleShape_Create(at_least(0.01, half_height), at_least(0.01, radius));
    if capsule.is_null() {
        return Err(NativeError::Cook);
    }
    let inner = capsule.cast::<JPH_Shape>();
    let rt = JPH_RotatedTranslatedShapeSettings_Create2(
        &zero_vec(),
        &quarter_turn_x(),
        inner.cast_const(),
    );
    if rt.is_null() {
        JPH_Shape_Destroy(inner);
        return Err(NativeError::Cook);
    }
    let wrapper = JPH_RotatedTranslatedShapeSettings_CreateShape(rt).cast::<JPH_Shape>();
    JPH_ShapeSettings_Destroy(rt.cast());
    if wrapper.is_null() {
        JPH_Shape_Destroy(inner);
        return Err(NativeError::Cook);
    }
    Ok((wrapper, inner))
}

/// `MakeCharacterSettings` (3172) over the `JPH_CharacterVirtualSettings_Init`
/// defaults, as the binding's `ToNative` writes them: the explicit fields over
/// everything `Init` set. The caller fills in the one field that is a pointer:
/// the cooked standing capsule. The defaults themselves are written directly,
/// not taken from a per-call `Init` — see `character_settings_defaults`.
pub(crate) fn character_settings(
    desc: &MarkerDesc,
    scene: &super::SceneSettings,
) -> JPH_CharacterVirtualSettings {
    character_settings_for(
        desc.radius,
        desc.max_slope_angle,
        desc.mass,
        desc.push_strength,
        scene,
    )
}

/// The same six fields the pin's `MakeCharacterSettings` (3172-3187) writes,
/// over the values a caller holds rather than over a descriptor. The create
/// reaches it through [`character_settings`] (3043);
/// `ReplaceCharacterForSupportRadius` (3920) reaches it over a record, whose
/// radius, slope, mass and push strength the record keeps of its own. The
/// shape stays the caller's to fill: both callers cook one first.
pub(crate) fn character_settings_for(
    radius: f32,
    max_slope_angle: f32,
    mass: f32,
    push_strength: f32,
    scene: &super::SceneSettings,
) -> JPH_CharacterVirtualSettings {
    let mut settings = character_settings_defaults();
    settings.base.up = JPH_Vec3 {
        x: 0.0,
        y: 0.0,
        z: 1.0,
    };
    settings.base.supportingVolume = JPH_Plane {
        normal: JPH_Vec3 {
            x: 0.0,
            y: 0.0,
            z: 1.0,
        },
        distance: -at_least(0.01, radius),
    };
    settings.base.maxSlopeAngle = max_slope_angle;
    settings.base.enhancedInternalEdgeRemoval = scene.avatar_enhanced_edge_removal;
    settings.mass = mass;
    settings.maxStrength = at_least(0.0, push_strength) * PUSH_STRENGTH_BASE_NEWTONS;
    settings
}

/// The `JPH_CharacterVirtualSettings_Init` defaults (joltc.cpp 8427-8454,
/// over Jolt 5.6's `CharacterVirtualSettings` and `CharacterBaseSettings`
/// constructor defaults), written directly. `Init` cannot run per character:
/// on a shapeless default settings it allocates an `EmptyShapeSettings`
/// (refcount 1; its pointer is a C++ local in `JPH_CharacterBaseSettings_Init`,
/// joltc.cpp 8149-8150, unreachable after the call) and an `EmptyShape`
/// (refcount 2: the settings' cached result and the caller's `base.shape`),
/// and `character_settings` overwrites `base.shape` with the cooked capsule
/// without freeing either — one leaked shape pair per avatar arrival, without
/// bound over the region's uptime. The pin's binding leaks the same pair per
/// managed settings object (JoltPhysicsSharp 2.22.0 decompiled: its constructor
/// calls `Init` on a stack local); TRANQUILLITY_BUGS.md TB277 records that.
///
/// `the_direct_defaults_match_the_binding_init` compares every field below
/// against a live `Init` on each test run, so the transcription cannot drift.
/// `ID` is the one non-constant default, taken from `next_character_id`, the
/// replica of Jolt's own counter; the null `shape` is the fix's point — the
/// caller fills the capsule, and nothing ever holds the leaked pair.
fn character_settings_defaults() -> JPH_CharacterVirtualSettings {
    JPH_CharacterVirtualSettings {
        base: JPH_CharacterBaseSettings {
            // `Vec3::sAxisY()` (CharacterBase.h 34).
            up: JPH_Vec3 {
                x: 0.0,
                y: 1.0,
                z: 0.0,
            },
            // `Plane(Vec3::sAxisY(), -1.0e10f)` (CharacterBase.h 39).
            supportingVolume: JPH_Plane {
                normal: JPH_Vec3 {
                    x: 0.0,
                    y: 1.0,
                    z: 0.0,
                },
                distance: -1.0e10,
            },
            // `DegreesToRadians(50.0f)` (CharacterBase.h 42; Math.h 16-19
            // writes it `inV * (JPH_PI / 180.0f)`, the association this
            // mirrors).
            maxSlopeAngle: 50.0 * (std::f32::consts::PI / 180.0),
            // CharacterBase.h 45.
            enhancedInternalEdgeRemoval: false,
            // `Init` stores a leaked `EmptyShape` here (joltc.cpp 8149-8152);
            // the direct write carries null and the caller fills the capsule.
            shape: std::ptr::null(),
        },
        ID: next_character_id(),
        // CharacterVirtual.h 37 and 40.
        mass: 70.0,
        maxStrength: 100.0,
        // `Vec3::sZero()` (CharacterVirtual.h 43).
        shapeOffset: JPH_Vec3 {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        },
        // `EBackFaceMode::CollideWithBackFaces` (CharacterVirtual.h 46), the
        // bindings' enum constant 1.
        backFaceMode: JPH_BackFaceMode_CollideWithBackFaces,
        // CharacterVirtual.h 47-55, the library's own defaults.
        predictiveContactDistance: 0.1,
        maxCollisionIterations: 5,
        maxConstraintIterations: 15,
        minTimeRemaining: 1.0e-4,
        collisionTolerance: 1.0e-3,
        characterPadding: 0.02,
        maxNumHits: 256,
        hitReductionCosMaxAngle: 0.999,
        penetrationRecoverySpeed: 1.0,
        // `mInnerBodyShape` is null, so `Init` skips it (joltc.cpp 8449-8453)
        // and the memset zero stands.
        innerBodyShape: std::ptr::null(),
        // The default `BodyID` is the invalid one (BodyID.h 17, 24-26; the
        // member is CharacterVirtual.h 65), whose
        // `GetIndexAndSequenceNumber` is its raw value.
        innerBodyIDOverride: INVALID_CHARACTER_ID,
        // CharacterVirtual.h 68.
        innerBodyLayer: 0,
    }
}

/// Jolt's `CharacterID` counter (`CharacterID.h` 74-92): starts at 1, each
/// call takes the next value and skips the invalid id. The per-call `Init`
/// consumed it; the direct-write defaults take it per character, so characters
/// get the same sequential ids the binding's per-call `Init` gave them.
static NEXT_CHARACTER_ID: AtomicU32 = AtomicU32::new(1);

/// `CharacterID::cInvalidCharacterID` (`CharacterID.h` 17), the id the counter
/// skips; also the raw value of the default `BodyID` (`BodyID.h` 17, 24-26),
/// which `innerBodyIDOverride` carries.
const INVALID_CHARACTER_ID: u32 = 0xFFFF_FFFF;

fn next_character_id() -> u32 {
    loop {
        let next = NEXT_CHARACTER_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if next != INVALID_CHARACTER_ID {
            return next;
        }
    }
}

/// The Z-up remap of the stair settings (4242-4256): the step-up height and
/// the stick-to-floor pull come from the record's step height, over the
/// JoltPhysicsSharp 2.22.0 constructor's defaults for the four fields the
/// remap does not touch.
pub(crate) fn extended_update(
    step_height: f32,
    step_up: bool,
    stick: bool,
) -> JPH_ExtendedUpdateSettings {
    JPH_ExtendedUpdateSettings {
        stickToFloorStepDown: if stick {
            vec3([0.0, 0.0, -at_least(0.05, step_height)])
        } else {
            zero_vec()
        },
        walkStairsStepUp: if step_up {
            vec3([0.0, 0.0, at_least(0.0, step_height)])
        } else {
            zero_vec()
        },
        walkStairsMinStepForward: STEP_MIN_FORWARD,
        walkStairsStepForwardTest: STEP_FORWARD_TEST,
        walkStairsCosAngleForwardContact: stairs_cos_angle(),
        walkStairsStepDownExtra: zero_vec(),
    }
}

fn vec3(v: [f32; 3]) -> JPH_Vec3 {
    JPH_Vec3 {
        x: v[0],
        y: v[1],
        z: v[2],
    }
}

fn quat(q: [f32; 4]) -> JPH_Quat {
    JPH_Quat {
        x: q[0],
        y: q[1],
        z: q[2],
        w: q[3],
    }
}

fn arr3(v: JPH_Vec3) -> [f32; 3] {
    [v.x, v.y, v.z]
}

fn position_of(ch: *mut JPH_CharacterVirtual) -> [f32; 3] {
    let mut position = zero_vec();
    // SAFETY: the caller holds `system_lock`; `ch` is a live controller and
    // the getter copies one vector into the local.
    unsafe {
        JPH_CharacterVirtual_GetPosition(ch, &mut position);
    }
    arr3(position)
}

/// `Vector3.LengthSquared`: `(X*X + Y*Y) + Z*Z`, the left-to-right sum.
fn length_sq(v: [f32; 3]) -> f32 {
    (v[0] * v[0] + v[1] * v[1]) + v[2] * v[2]
}

/// `Vector3.Length`.
fn length(v: [f32; 3]) -> f32 {
    length_sq(v).sqrt()
}

/// `Vector3.Dot`: `(a.X*b.X + a.Y*b.Y) + a.Z*b.Z`, the left-to-right sum.
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] * b[0] + a[1] * b[1]) + a[2] * b[2]
}

/// `Quaternion.LengthSquared`.
fn dot4(q: [f32; 4]) -> f32 {
    ((q[0] * q[0] + q[1] * q[1]) + q[2] * q[2]) + q[3] * q[3]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One run of the pushes recording: the cap and the recovery the backend
    /// ran under, and its vectors.
    struct PushRun {
        cap: f32,
        recovery: f32,
        vectors: Vec<(String, PushVector)>,
    }

    /// One vector: the record's four inputs, the velocity and step length
    /// given to `ApplyPushes`, and everything the pin's call returned or
    /// wrote back.
    struct PushVector {
        flying: bool,
        push: [f32; 3],
        pending: [f32; 3],
        allowance: f32,
        vel: [f32; 3],
        out_vel: [f32; 3],
        out_push: [f32; 3],
        out_pending: [f32; 3],
        out_allowance: f32,
    }

    impl Default for PushVector {
        fn default() -> Self {
            Self {
                flying: false,
                push: [0.0; 3],
                pending: [0.0; 3],
                allowance: 0.0,
                vel: [0.0; 3],
                out_vel: [0.0; 3],
                out_push: [0.0; 3],
                out_pending: [0.0; 3],
                out_allowance: 0.0,
            }
        }
    }

    fn hex_one(rest: &[&str], what: &str) -> f32 {
        assert_eq!(rest.len(), 1, "{what}: one hex float expected");
        f32::from_bits(u32::from_str_radix(rest[0], 16).expect("hex bits"))
    }

    fn hex_vec(rest: &[&str], what: &str) -> [f32; 3] {
        assert_eq!(rest.len(), 3, "{what}: three hex floats expected");
        [
            hex_one(&rest[..1], what),
            hex_one(&rest[1..2], what),
            hex_one(&rest[2..3], what),
        ]
    }

    /// The fixture's step length and runs. The header's provenance and
    /// descriptor lines are the recorder's; a key this test does not know is
    /// a failure, not a skip.
    fn parse_pushes(text: &str) -> (f32, Vec<PushRun>) {
        let mut dt = f32::NAN;
        let mut runs: Vec<PushRun> = Vec::new();
        let mut name = String::new();
        let mut cap = f32::NAN;
        let mut recovery = f32::NAN;
        let mut vectors: Vec<(String, PushVector)> = Vec::new();
        let mut current: Option<(String, PushVector)> = None;
        for line in text.lines() {
            let mut words = line.split_whitespace();
            let Some(key) = words.next() else { continue };
            let rest: Vec<&str> = words.collect();
            match key {
                "dt" => dt = hex_one(&rest, "dt"),
                "run" => {
                    if let Some(pair) = current.take() {
                        vectors.push(pair);
                    }
                    if !name.is_empty() {
                        runs.push(PushRun {
                            cap,
                            recovery,
                            vectors: std::mem::take(&mut vectors),
                        });
                    }
                    name = rest.first().expect("run name").to_string();
                    cap = f32::NAN;
                    recovery = f32::NAN;
                }
                "push_max_speed" => cap = hex_one(&rest, "push_max_speed"),
                "push_recovery" => recovery = hex_one(&rest, "push_recovery"),
                "vector" => {
                    if let Some(pair) = current.take() {
                        vectors.push(pair);
                    }
                    current = Some((
                        rest.first().expect("vector name").to_string(),
                        PushVector::default(),
                    ));
                }
                "format"
                | "channel"
                | "scenario"
                | "baseline"
                | "source"
                | "source_record"
                | "source_settings"
                | "native_file"
                | "native_size"
                | "native_sha256"
                | "native_rid"
                | "native_origin"
                | "desc_position"
                | "desc_orientation"
                | "desc_half_height"
                | "desc_radius"
                | "desc_mass"
                | "desc_friction"
                | "desc_max_slope"
                | "desc_step_height"
                | "desc_push_strength"
                | "desc_jump_speed"
                | "desc_wants_contact_events"
                | "desc_user_data" => {}
                _ => {
                    let (_, vector) = current.as_mut().expect("vector field outside a vector");
                    match key {
                        "flying" => vector.flying = rest[0] == "1",
                        "push" => vector.push = hex_vec(&rest, "push"),
                        "pending" => vector.pending = hex_vec(&rest, "pending"),
                        "allowance" => vector.allowance = hex_one(&rest, "allowance"),
                        "vel" => vector.vel = hex_vec(&rest, "vel"),
                        "out_vel" => vector.out_vel = hex_vec(&rest, "out_vel"),
                        "out_push" => vector.out_push = hex_vec(&rest, "out_push"),
                        "out_pending" => vector.out_pending = hex_vec(&rest, "out_pending"),
                        "out_allowance" => vector.out_allowance = hex_one(&rest, "out_allowance"),
                        other => panic!("unexpected line {other}"),
                    }
                }
            }
        }
        if let Some(pair) = current.take() {
            vectors.push(pair);
        }
        if !name.is_empty() {
            runs.push(PushRun {
                cap,
                recovery,
                vectors,
            });
        }
        (dt, runs)
    }

    /// FIX 1's proof, and the only pin-side evidence `ApplyPushes` has: the
    /// three scenario recordings never send a push, so the quadratic, the cap,
    /// the flying branch, the slow-only clamp and the allowance refill close
    /// here against `avatar-pushes.txt` — the pinned backend's own
    /// `ApplyPushes` (4031-4062), driven directly on the deterministic
    /// linux-x64 joltc, under three caps: 5, 0 and NaN, the last two taking
    /// the early return (4034-4039) that a port writing `cap <= 0f` would
    /// miss. Every vector compares the returned velocity and the record's
    /// three written fields, bit for bit; the vectors that separate the two
    /// roots of the quadratic (the aligned hit, the opposed hit, the
    /// above-cap slow-only clamp and the small cross term) fail the pre-fix
    /// formula, which squares the whole numerator.
    #[test]
    fn apply_pushes_matches_the_recording() {
        let text = include_str!("../../../../fixtures/jolt-record/avatar-pushes.txt");
        let (dt, runs) = parse_pushes(text);
        // The replay is pure arithmetic, so the capture's provenance is tied
        // to the pinned deterministic joltc the way the sibling avatar
        // recordings tie theirs (run_avatar_recording's baseline line).
        let field = |key: &str| -> String {
            let prefix = format!("{key} ");
            text.lines()
                .find_map(|line| line.strip_prefix(&prefix).map(str::to_owned))
                .unwrap_or_else(|| panic!("the fixture's {key} line"))
        };
        assert_eq!(field("scenario"), "avatar-pushes");
        assert_eq!(field("channel"), "backend");
        assert_eq!(
            field("baseline"),
            "det-886e0886-linux-x64",
            "the capture's pinned joltc anchor"
        );
        assert_eq!(
            field("native_sha256"),
            "27EFC48C813E75294DA11EAF22618BC1E0A5426A50EDDE7870EF4A60C8E4288B",
            "the capture ran the pinned native file"
        );
        assert_eq!(field("native_origin"), "Rebuilt");
        assert_eq!(field("native_rid"), "linux-x64");
        assert!(dt > 0.0, "the recording's step length");
        assert_eq!(runs.len(), 3, "the cap, zero and NaN runs");
        let vectors: usize = runs.iter().map(|run| run.vectors.len()).sum();
        assert_eq!(vectors, 10, "eight cap vectors and two early returns");
        for run in &runs {
            assert!(run.recovery > 0.0, "the run's recovery");
            for (name, v) in &run.vectors {
                // The entry's pointers are never touched: `apply_pushes` is
                // the record's four fields and arithmetic, and the recording
                // proves every bit of it.
                let mut entry = CharacterEntry {
                    handle: 0,
                    character: std::ptr::null_mut(),
                    wrapper: std::ptr::null_mut(),
                    inner: std::ptr::null_mut(),
                    marker: 0,
                    marker_handle: 0,
                    desired: [0.0; 3],
                    jump_requested: false,
                    flying: v.flying,
                    push: v.push,
                    pending_push: v.pending,
                    push_allowance: v.allowance,
                    step_velocity: [0.0; 3],
                    moved_velocity: [0.0; 3],
                    placed: false,
                    jump_speed: 0.0,
                    mass: 0.0,
                    step_height: 0.0,
                    loose_at_side: false,
                    buoyancy: 0.0,
                    stand_half: 0.0,
                    capsule_half_height: 0.0,
                    capsule_radius: 0.0,
                    support_radius: 0.0,
                    max_slope_angle: 0.0,
                    push_strength: 0.0,
                    user_data: 0,
                    #[cfg(test)]
                    last_extended: None,
                };
                let out = apply_pushes(&mut entry, v.vel, run.cap, run.recovery, dt);
                let where_ = format!("{name} (run cap {:08X})", run.cap.to_bits());
                assert_eq!(
                    out.map(f32::to_bits),
                    v.out_vel.map(f32::to_bits),
                    "the returned velocity, {where_}"
                );
                assert_eq!(
                    entry.push.map(f32::to_bits),
                    v.out_push.map(f32::to_bits),
                    "the carried push, {where_}"
                );
                assert_eq!(
                    entry.pending_push.map(f32::to_bits),
                    v.out_pending.map(f32::to_bits),
                    "the pending push, {where_}"
                );
                assert_eq!(
                    entry.push_allowance.to_bits(),
                    v.out_allowance.to_bits(),
                    "the allowance, {where_}"
                );
            }
        }
    }

    fn assert_same_bits(what: &str, a: f32, b: f32) {
        assert_eq!(a.to_bits(), b.to_bits(), "{what}");
    }

    /// FIX 3's proof: the direct-write defaults are the
    /// `JPH_CharacterVirtualSettings_Init` defaults, field for field. The test
    /// calls the real `Init` once — leaking its one unreachable
    /// `EmptyShapeSettings`/`EmptyShape` pair, the bounded once-per-process
    /// leak the direct write removes from the production path — and compares
    /// every field's bits against it. `ID` is the one field that cannot be
    /// compared: Jolt's counter (`CharacterID.h` 74-92) advances per `Init`
    /// call in whatever order the parallel tests run, so the test checks the
    /// direct write's id is a valid counter value instead.
    #[test]
    fn the_direct_defaults_match_the_binding_init() {
        // The `new` inside `Init` needs Jolt's foundation up: every production
        // path has it up (`PhysicsSystem::new` calls `ensure_foundation`
        // first), and run alone this test must raise it too — without it the
        // allocator is uninitialized and the call segfaults.
        super::super::ensure_foundation().expect("the Jolt foundation");
        let mut init = std::mem::MaybeUninit::<JPH_CharacterVirtualSettings>::uninit();
        // SAFETY:
        // Ownership: the settings struct is a local; `Init` writes every field
        // before `assume_init` reads it back. The pointers it stores (the
        // leaked empty-shape pair, joltc.cpp 8149-8152) are never
        // dereferenced: the comparison reads their addresses as data, and the
        // pair outlives the process by design.
        // Lifetime: nothing here frees or reborrows them; the local struct
        // goes out of scope without a release, which is exactly what the
        // production path no longer does.
        // Threading: `Init` is a pure writer into the local; the pair is
        // process-global by Jolt's design and no other thread reads it.
        // Bounds: one fully written struct.
        let init = unsafe {
            JPH_CharacterVirtualSettings_Init(init.as_mut_ptr());
            init.assume_init()
        };
        let direct = character_settings_defaults();
        assert!(
            direct.base.shape.is_null(),
            "the direct write carries no shape; the caller fills the capsule"
        );
        assert!(
            !init.base.shape.is_null(),
            "Init stores the leaked empty shape"
        );
        assert_same_bits("base.up.x", direct.base.up.x, init.base.up.x);
        assert_same_bits("base.up.y", direct.base.up.y, init.base.up.y);
        assert_same_bits("base.up.z", direct.base.up.z, init.base.up.z);
        assert_same_bits(
            "base.supportingVolume.normal.x",
            direct.base.supportingVolume.normal.x,
            init.base.supportingVolume.normal.x,
        );
        assert_same_bits(
            "base.supportingVolume.normal.y",
            direct.base.supportingVolume.normal.y,
            init.base.supportingVolume.normal.y,
        );
        assert_same_bits(
            "base.supportingVolume.normal.z",
            direct.base.supportingVolume.normal.z,
            init.base.supportingVolume.normal.z,
        );
        assert_same_bits(
            "base.supportingVolume.distance",
            direct.base.supportingVolume.distance,
            init.base.supportingVolume.distance,
        );
        assert_same_bits(
            "base.maxSlopeAngle",
            direct.base.maxSlopeAngle,
            init.base.maxSlopeAngle,
        );
        assert_eq!(
            direct.base.enhancedInternalEdgeRemoval, init.base.enhancedInternalEdgeRemoval,
            "base.enhancedInternalEdgeRemoval"
        );
        assert_ne!(
            direct.ID, INVALID_CHARACTER_ID,
            "the counter's id is a valid character id"
        );
        assert_same_bits("mass", direct.mass, init.mass);
        assert_same_bits("maxStrength", direct.maxStrength, init.maxStrength);
        assert_same_bits("shapeOffset.x", direct.shapeOffset.x, init.shapeOffset.x);
        assert_same_bits("shapeOffset.y", direct.shapeOffset.y, init.shapeOffset.y);
        assert_same_bits("shapeOffset.z", direct.shapeOffset.z, init.shapeOffset.z);
        assert_eq!(direct.backFaceMode, init.backFaceMode, "backFaceMode");
        assert_same_bits(
            "predictiveContactDistance",
            direct.predictiveContactDistance,
            init.predictiveContactDistance,
        );
        assert_eq!(
            direct.maxCollisionIterations, init.maxCollisionIterations,
            "maxCollisionIterations"
        );
        assert_eq!(
            direct.maxConstraintIterations, init.maxConstraintIterations,
            "maxConstraintIterations"
        );
        assert_same_bits(
            "minTimeRemaining",
            direct.minTimeRemaining,
            init.minTimeRemaining,
        );
        assert_same_bits(
            "collisionTolerance",
            direct.collisionTolerance,
            init.collisionTolerance,
        );
        assert_same_bits(
            "characterPadding",
            direct.characterPadding,
            init.characterPadding,
        );
        assert_eq!(direct.maxNumHits, init.maxNumHits, "maxNumHits");
        assert_same_bits(
            "hitReductionCosMaxAngle",
            direct.hitReductionCosMaxAngle,
            init.hitReductionCosMaxAngle,
        );
        assert_same_bits(
            "penetrationRecoverySpeed",
            direct.penetrationRecoverySpeed,
            init.penetrationRecoverySpeed,
        );
        assert_eq!(direct.innerBodyShape, init.innerBodyShape, "innerBodyShape");
        assert_eq!(
            direct.innerBodyIDOverride, init.innerBodyIDOverride,
            "innerBodyIDOverride"
        );
        assert_eq!(direct.innerBodyLayer, init.innerBodyLayer, "innerBodyLayer");
    }

    /// Q146: the stick-to-floor sweep's floor and the step-up's clamp, the
    /// two constants no scenario recording can reach. Every recorded avatar
    /// carries the descriptor's `StepHeight` of 0.45 (`IPhysicsBackend.cs`
    /// 346-357), so the pin's `-MathF.Max(0.05f, rec.StepHeight)` (4253) and
    /// `MathF.Max(0f, rec.StepHeight)` (4252) both answer the step height
    /// there and the 0.05 floor never binds: a port that dropped it, or the
    /// step-up's clamp, would match every recorded bit. The expected values
    /// below are the C# formula's at heights the recordings never take — the
    /// floor's 0.05, the clamp's zero — not this port's `at_least` reads.
    #[test]
    fn the_stick_floor_and_the_step_clamp_are_the_pins() {
        // (step height, stick-down, step-up) as 4252 and 4253 compute them.
        let cases = [
            (0.45f32, -0.45f32, 0.45f32),
            (0.05, -0.05, 0.05),
            (0.049, -0.05, 0.049),
            (0.0, -0.05, 0.0),
            (-0.2, -0.05, 0.0),
        ];
        for (step_height, down, up) in cases {
            let ext = extended_update(step_height, true, true);
            assert_same_bits("stick-to-floor step-down", ext.stickToFloorStepDown.z, down);
            assert_same_bits(
                "stick-to-floor step-down x",
                ext.stickToFloorStepDown.x,
                0.0,
            );
            assert_same_bits(
                "stick-to-floor step-down y",
                ext.stickToFloorStepDown.y,
                0.0,
            );
            assert_same_bits("walk stairs step-up", ext.walkStairsStepUp.z, up);
            assert_same_bits("walk stairs step-up x", ext.walkStairsStepUp.x, 0.0);
            assert_same_bits("walk stairs step-up y", ext.walkStairsStepUp.y, 0.0);
        }
        // No stick, no pull (4249's false side); no step-up, no climb.
        let ext = extended_update(0.45, true, false);
        assert_eq!(
            arr3(ext.stickToFloorStepDown),
            [0.0f32; 3],
            "an unstuck step pulls down"
        );
        let ext = extended_update(0.45, false, true);
        assert_eq!(
            arr3(ext.walkStairsStepUp),
            [0.0f32; 3],
            "a loose side steps up"
        );
    }
}
