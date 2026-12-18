// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Physics for Ferroan.
//!
//! P3.0b ports the Jolt module's substep accumulator. A heartbeat past 16
//! steps drops the extra time and reports `physics.steps-per-frame`. P3.2c
//! reads `[Jolt]` and warns once when `[Startup] physics` is not `Jolt`.
//! P3.1 binds Jolt through `oxijolt-sys` from this crate only. P3.2a pads the
//! heightfield samples the way `SetTerrain` does, before the native cook.
//! P3.63 compares the stock drop's pre-contact samples with free flight until
//! the first land-start. A terrain body the backend cannot allocate is counted
//! and leaves the terrain missing.
//!
//! P3.5 creates a body asleep. A physical body wakes on the next simulate
//! unless it is selected, and a selected body stays kinematic. Volume detect
//! is the sensor layer. A phantom touches terrain only. The step reads pose,
//! activation and raw contact from the backend. Zero elapsed steps leave the
//! body where it was. The live set stops at `physics.max-bodies`.
//! P3.3 runs the heartbeat on a physics thread. The frame posts one heartbeat
//! and reads the pose after the reply. P3.3c steps the harness drop on a
//! region scene: both stored drop fixtures match bit for bit. P3.3d casts the
//! off-grid rest ray and the three analytic rays on that scene, bit for bit.
//! P3.3h steps a `CharacterVirtual` avatar outside the solve on that scene:
//! the stand, walk and stand-up-inside recordings close bit for bit on
//! linux-x64, and the pushes recording closes `ApplyPushes` directly.
//! P3.3b replays
//! the dilation window and
//! the stats
//! transform. A successful simulate contributes 1, and `SimPhysicsStepMs`
//! stays 20. P3.4 chooses an analytic box, sphere or cylinder. The dimensions
//! are the ones `CookPrimShape` passes. A non-uniform sphere is not analytic.
//! Mass, a ray and free flight before contact use that shape.
//! P3.6 replays the buoyancy boundary, the gravity factor, the vehicle
//! override and the child forward. P3.18a replays one frame of actor sets.
//! A successful contact is delivered or held, and a sound is the absolute
//! speed past 0.2 m/s. P3.11a decodes a mesh asset. Triangles come from the
//! old physics shape, then `physics_mesh`, then medium LOD, then high LOD.
//! P3.73 shares one asset request between the prims that need it, skips a prim
//! removed or changed before the answer, keeps a failed asset's prims boxes
//! for ten minutes, and counts one warning line per failed asset.
//! P3.7a extrudes one cut box's profile and path rings and its indexed
//! triangles. P3.7b extrudes the uncut straight box, prism and cylinder.
//! P3.68 extrudes a torus, a square tube on that hole, and the sphere.
//! P3.69 extrudes a hollow box, that box opened by the cut, a circle with a
//! square hole, a square with a circular hole, and a hollow torus. P3.70 sweeps path scale, shear, twist,
//! taper, skew, radius offset and revolutions on that same extrusion.
//! Vertices and triangles stop at `physics.prim-points`.
//! P3.10a samples a sculpt map: an asymmetric image, a 64×64 stride, a map that
//! must resize, poles, mirror, invert and the repeated edge pixel. A missing
//! image stays a box. JPEG 2000 is P3.10b. Nothing is cooked.
//! P3.9 splits a swept profile into candidate sectors and spans, including a
//! circle with a square hole. A fine
//! split past 64 cells is coarsened. Materialising a split past
//! `physics.prim-cells` is refused. The cook is P3.71.
//! P3.56 clamps a failed crossing to the interior, lifts Z by 0.2 m, zeros
//! linear velocity and unparks; P3.84 adds the vehicle's motor stop there
//! (`_vehicle?.StopMotors()`, queued like every state change the stepping host
//! defers). Out of bounds clamps Z and zeros both velocities. A crossing that
//! succeeds is Phase 4.
//! P3.19 stores a vehicle type, its documented and legacy presets, and script
//! parameter changes for both behaviour modes. The clamps, the per-axis times,
//! and flag add and remove are the stored result. No body is stepped. The
//! replay is P3.20a.
//! P3.20b steps that controller from the region scene: `JoltScene.StepVehicles`
//! runs ahead of the solve, `JoltPrim.StepVehicle`'s guards and its three
//! branches decide what runs, and `StepVehicleInEngine` arms the step force
//! provider the engine calls once per collision step and the last step
//! disarms. The provider is `VehicleStepProvider.cs` 35-179 over a native view
//! of the body, the controller and its snapshot live in the hub's entry while
//! attached and in the prim's host while a destroyed body hands them back, and
//! a vehicle the provider list's cap refuses gets the whole step now. The
//! channel is the pin's own harness boat scenario
//! (`fixtures/jolt-record/boat.txt`), which the replay matches bit for bit on
//! linux-x64 and inside the row's 2 percent and 3 percent vehicle envelope
//! everywhere; what the row does not port is in
//! [docs/found/Q161.md](../../../docs/found/Q161.md).
//! P3.27 records the twelve `jolt` command names, capacity text and metrics
//! text from fixed counts. Process RSS and the process thread count are
//! masked. `charframe` keeps a step window. P3.62 records the three terrain
//! probes — `terraintest`, `probe` and `heights` — against a recording ray
//! surface and heightmap; a coordinate token past 64 bytes is refused as
//! `physics.probe-token-bytes`. The sit, ray and reload queries are later
//! rows. No command is added to the Ferroan console.
//! P3.80 closes `jolt sensortest`, the avatar query marker diagnostic
//! (`JoltScene.cs` 963–994): the missing backend and the missing subject,
//! the two `Avatar`-filter overlap queries at the avatar and 100 m away,
//! every hit's identity through the body state's user data, the seated
//! verdict order, and the 32-hit window, where Pin9 truncates silently and
//! Ferroan reports `physics.sensor-query-hits`. No wall-clock field is in
//! the text. The replay is `fixtures/jolt-file/sensor`.
//! P3.81 closes `jolt avatarstatus`, the per-avatar character diagnostic
//! (`JoltScene.cs` 811–845): the missing backend and the missing subject with its
//! early return, the raw header count and step, one terrain raycast per avatar
//! that is not NaN about, the `expectedCentre = terrainZ + StandHalf + FeetOffset`
//! seat and its `dZ`, the three `groundBody` spellings, and the verdict chain in
//! the pin's order — NaN, flying, terrain PASS, prim PASS, unsupported, OFF. A
//! report past 256 avatars is refused as
//! `physics.avatar-status-avatars`, the depth of the scene's own character table.
//! No wall-clock field is in the text. The replay is
//! `fixtures/jolt-file/avatar-status`.
//! P3.83 closes `jolt vehiclestatus`, the live vehicle-state diagnostic
//! (`JoltScene.cs` 854–866): the missing backend line before the region stamp,
//! the raw prim and vehicle counts and the water level in the header, the
//! NO-prim line with no early return — an empty scene still prints the legend,
//! unlike `avatarstatus` — and one line per vehicle: the LocalID left-aligned
//! at six, the raw name, the physical flag, and `VehicleInfo`'s four live
//! reads (`JoltPrim.cs` 194–200): the type member name from the pin's own
//! mapping, the active flag derived from the same source, and the Buoyancy and
//! HoverHeight params at two decimals. The legend's hardcoded `type=Boat`
//! differs from the lines' `TYPE_BOAT`; the found record names the pair. A
//! report past 8,388,606 prims is refused as `physics.vehicle-status-prims`,
//! the scene's own admission depth. No wall-clock field is in the text and the
//! report reads no body. The replay is `fixtures/jolt-file/vehicle-status`. No
//! command is added to the Ferroan console.
//! P3.58 records an interval with physics disabled. The constructor reads the
//! stored flag, then `RegionLoaded` sets `PhysicsEnabled` true. The estate
//! debug request and the console physics key change it later. `UpdatePhysics`
//! does not run. Scheduled object updates and presence updates still run.
//! Pending rays and the pose stay as they were. That frame is not one physics
//! step. P3.59 turns the flag back on through the same estate request and the
//! same console key. The next simulate answers a queued script ray and inserts
//! a queued body before the step, then advances the pose. A failed heartbeat
//! leaves both queued.
//! P3.47 steps a move-to-target, a hover and a ground repel from the pose at
//! the start of the step. A cancelled repel leaves the velocity it was given.
//! Settling at the hover height turns gravity off. An off-grid height is the
//! supplied ground, not a terrain sample. The same laws run on one physical
//! body: a move, a cancel that restores gravity, hover and repel at two
//! heights, a grab that suppresses hover, and a switch to the Second Life
//! spring. This is not vehicle hover.
//! P3.43 replays two airborne drags through the core grab handler and its
//! release bit for bit (`fixtures/jolt-record/grab.txt`): the release leaves
//! the velocity alone and gravity acts again from the release step.
//! P3.48 steps the rotation look-at from the same pose: the Second Life
//! critically damped spring and the InWorldz Halcyon law over one body, the
//! quaternion a request carries, refused when it is not finite or is shorter
//! than the minimum length, and the cancellation that ends the spin. A
//! strength under the 0.0445 minimum acts nothing and keeps the request, and a
//! spin a script wrote is given back when the target is switched off. This is
//! not a vehicle's steering.
//! Unsafe is allowed in `native`, and in `ferroan-scripting` once that crate
//! exists. The workspace forbids it everywhere else.

#![deny(unsafe_code)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

mod analytic;
mod angular_spring;
mod avatar_status;
mod body_flags;
#[cfg(all(test, target_os = "linux"))]
mod bounded_observation;
mod camera_ray;
mod character;
mod collision;
mod console_cmds;
mod cook_select;
mod crossing;
mod dilation;
mod engine_identity;
mod falling;
#[cfg(test)]
mod grab;
mod gravity;
mod hull_cells;
mod jolt_config;
#[cfg(test)]
mod keyframed;
mod landing_ray;
mod live_flags;
mod materials;
mod mesh;
mod mesh_cache;
#[allow(unsafe_code)]
mod native;
mod net_sort;
mod physical_limits;
mod physics_enabled;
#[cfg(test)]
mod pose;
mod prim_rings;
mod ray_budget;
mod ray_casts;
mod rez_ray;
mod script_force;
mod sculpt;
mod sensor_query;
mod sit_ray;
mod substep;
mod target_body;
mod targets;
mod terrain;
mod terrain_probe;
mod thread;
mod vehicle_body;
mod vehicle_laws;
mod vehicle_math;
mod vehicle_params;
mod vehicle_solver;
mod vehicle_status;
mod vehicle_step;

pub use analytic::{
    AnalyticShape, Flight, PrimCuts, RayHit, analytic_mass, analytic_ray, analytic_shape,
    free_flight,
};
pub use avatar_status::{
    AvatarState, CAST_DIRECTION, CAST_MAX, CAST_ORIGIN_Z, MAX_REPORTED_AVATARS, SUPPORT_TOLERANCE,
    avatar_status, dz, expected_centre,
};
pub use body_flags::{
    BodyLayer, BodyMotion, CreatedBody, FlagBody, InsertError, PlacedBody, ResizeReply, StepOwner,
    StepView, TableFull, Wake, activate_pending, create_body,
};
pub use camera_ray::{
    CAMERA_FILTER_BITS, CAMERA_RAY_BACKLOG, CLOCK_FREQUENCY, CameraRay, CameraReply,
    DEFAULT_BUDGET_MS, base_miss, queue_miss, supports_ray,
};
pub use character::{
    Capsule, DEFAULT_AVATAR_MASS, DEFAULT_AVATAR_SIZE, EDGE_MARGIN, GroundFlags, Intent,
    MarkerDesc, MarkerRequest, PlaceBack, RegionClamp, Reground, ShapeState, SpeedFactors,
    TERRAIN_UNBURY_EPS, capsule_from_size, contact_wanted_after_subscribe,
    contact_wanted_after_unsubscribe, desired_velocity, ground_flags, jump_latch_after_drain,
    jump_latch_on_press, keep_in_region, marker_body_user_data, marker_descriptor, mass_for,
    movement_sends_latch, place_back_on_ground, reground, stand_half_for, store_buoyancy,
    store_position, store_target, try_compute_unbury,
};
pub use collision::{
    AVATAR_FEET_NORMAL_Z, Actor, ActorSets, ContactPhase, ContactReport, Delivery, FrameInput,
    FrameOutput, KeptContact, MIN_REPEAT_EPSILON, MIN_REPEAT_SECONDS, TOP_COLLIDER_CAP, UNIT_W,
    collision_plane, collision_sound, top_colliders,
};
pub use console_cmds::{
    JoltConsole, MAX_METRICS_REGIONS, MetricInterval, MetricSnapshot, READ_ONLY_COMMANDS,
    RegionMetric, jolt_console_text, metrics_report,
};
pub use cook_select::{
    CookBackend, CookCall, CookChoice, SMALL_MESH_SIDE, cook_as_hull, same_share_key, select_cook,
    select_cook_with_backend, use_hull_list,
};
pub use crossing::{
    BoundsPrim, CrossingError, CrossingVehicle, EdgePrim, RegionAway, Unpark, crossing_failure,
    crossing_failure_vehicle, leave_out_of_bounds,
};
pub use dilation::{
    DILATION_WINDOW, DilationWindow, PHYSICS_STEP_MS, StatsInputs, StatsReport, accumulate_frame,
    report_stats, statistics_fps_factor,
};
pub use engine_identity::{ENGINE_NAME, ENGINE_TYPE};
pub use falling::falling_sample_matches;
pub use gravity::{
    GravityActor, GravityScale, GravityWrite, legacy_buoyancy, script_gravity_factor, set_buoyancy,
    set_linked_buoyancy, set_vehicle_type,
};
pub use hull_cells::{
    CellCandidate, MAX_CELLS, RingPoint, build_candidates, candidate_cell_counts, fine_candidate,
    materialize_cells,
};
pub use jolt_config::{
    BasicForces, JoltConfig, JoltLoad, MaterialCombine, VehicleBehaviour, VehiclePresetSet, load,
    startup_physics_warning,
};
pub use landing_ray::{
    Arrival, LANDING_FILTER_BITS, Landing, LandingHit, PHYS_MIN_SKIP_GAP, PHYS_NUMBER_COLLISIONS,
    PHYS_SEARCH_HEIGHT, PHYS_SKIP_GAP_DELTA, TELEPORT_VIA_HG_LOGIN, TELEPORT_VIA_LOCATION,
    TELEPORT_VIA_LOGIN, TELEPORT_VIA_REGION_ID, arrival_landing,
};
pub use live_flags::{
    collision_layer, layer_change_keeps_body, phantom_fall_matches, physical_toggle_recreates,
};
pub use mesh::{DecodedMesh, decode_mesh_asset};
pub use mesh_cache::{
    MESH_ASSET_FAILED_CAP, MESH_ASSET_RETRY_MS, MESH_ASSET_WAITING_CAP, MeshArrival,
    MeshAssetCache, MeshReceived, MeshRequest, SCULPT_MESH, is_mesh_prim, is_sculpt_prim,
    same_asset, wants_mesh_asset,
};
pub use native::{
    AnalyticKind, CarriedPose, ComplexityRefusal, CompoundChild, JOLT_COMMIT, JOLT_VERSION,
    JOLTC_COMMIT, JOLTC_EXT_REVISION, NativeError, PhysicsSystem, PrimBodyState, PrimCookKind,
    PrimDynamics, PrimToggle, ProfilePrim, SceneBodyState, SceneCharacterState, SceneContactPhase,
    SceneContactReport, SceneCounts, ScenePrim, ScenePrimShape, ScenePrimState, SceneRayHit,
    ShapeId, ShapeStore, VehicleBranch, VehicleDrive, VehicleStatus,
};
pub use physical_limits::{PhysicalVerdict, check_extent, include_part, reported_shape_cost};
pub use physics_enabled::{
    Interval, console_physics, estate_physics, estate_scripts, interval_frame,
    physics_enabled_text, startup_override,
};
pub use prim_rings::{
    CircularPrim, CutBox, PrimRings, StraightPrim, circular_rings, cut_box_rings, straight_rings,
};
pub use ray_budget::{
    BudgetCounters, RayBudgetConfig, RayBudgetReport, RayBudgets, RayCapacityStats, RayCastBudget,
    RayCastStatus, RayClock, RayTimeExceeded, SystemClock, allowed_ticks, budget_ms, ticks_to_ms,
};
pub use ray_casts::{
    FILTER_AGENT, FILTER_ALL, FILTER_ALL_BUT_LAND, FILTER_ALL_PRIMS, FILTER_BACK_FACE_CULL,
    FILTER_CLOSEST_AND_BACK_CULL, FILTER_CLOSEST_HIT, FILTER_CONTACTS_UNIMPORTANT, FILTER_LAND,
    FILTER_LSL_PHANTOM, FILTER_NONPHYSICAL, FILTER_PHANTOM, FILTER_PHYSICAL,
    FILTER_PRIMS_NON_PHANTOM, FILTER_PRIMS_NON_PHANTOM_AGENTS, FILTER_VOLUME_DTC, FILTER_WATER,
    PrimActor, ScriptRayCast, WorldCast, WorldHit, budget_for, kind_bits, to_query_filter,
};
pub use rez_ray::{REZ_FILTER_BITS, REZ_HIT_COUNT, RezHit, rez_block, rez_placement};
pub use sculpt::{
    SCULPT_LOD, SculptImage, SculptKind, SculptMesh, missing_sculpt_box, sculpt_from_type_byte,
    sculpt_mesh,
};
pub use sensor_query::{
    AVATAR_QUERY_FILTER, AvatarOverlap, FAR_OFFSET, MAX_QUERY_HITS, QUERY_RADIUS, ScenePresence,
    SensorAvatar, SensorWindow, far_center, first_root_avatar, near_center, sensor_test,
};
pub use sit_ray::{
    RAY_SIT_FLAGS, STATUS_IGNORE, STATUS_NO_SURFACE, STATUS_SEATED, STATUS_WIDE_TOP, SitCast,
    SitPart, SitResponse, sit,
};
pub use substep::{MAX_STEPS_PER_FRAME, RateError, SubstepAccumulator};
pub use target_body::{
    TargetCommand, TargetDrive, TargetFlags, TargetPose, TargetSettings, TargetWrite,
};
pub use targets::{
    AT_HOVER_HEIGHT_TOLERANCE, HOVER_DAMPING_MULTIPLIER, HoverMeasure, HoverStep,
    MIN_HOVER_DAMPING_VELOCITY, SCRIPT_HOVER_DAMPING, STEP_SECONDS, height_above, hover,
    move_to_velocity,
};
pub use terrain::{GroundMapError, GroundSpan, TerrainOwner, pad_heightfield};
pub use terrain_probe::{
    MAX_PROBE_TOKEN_BYTES, TerrainProbeBackend, TerrainProbeFilter, TerrainProbeHeightmap,
    TerrainProbeHit, TerrainProbeScene, terrain_command_lines,
};
pub use thread::{
    BodyEdit, BodyReply, HeldWork, InertiaData, Physics, Pose, REQUEST_QUEUE, RayReply, Refusal,
    SpawnError, Step, StockBox,
};
pub use vehicle_body::{
    MotorRunningState, StepBody, StepInfo, VehicleBody, VehicleStepHost, VehicleStepListener,
    VehicleStepProvider,
};
pub use vehicle_laws::VehicleSettings;
pub use vehicle_math::{Quat, Vec3};
pub use vehicle_params::{Kind, VehicleLimits, VehicleParams};
pub use vehicle_status::{
    MAX_REPORTED_PRIMS, VehicleStatusPrim, type_name, vehicle_info, vehicle_status,
};
pub use vehicle_step::{DriverView, Dynamics, VehicleController};

#[cfg(test)]
mod character_oracle;
#[cfg(test)]
mod jolt_config_oracle;
#[cfg(test)]
mod jolt_file_oracle;
#[cfg(test)]
mod jolt_matched_oracle;
#[cfg(test)]
mod jolt_record_oracle;
