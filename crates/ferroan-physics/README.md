# ferroan-physics

Jolt physics for one region, and the heartbeat substep accumulator (Phase 3).

## Jolt binding

This is the only crate that calls Jolt (native C++). It depends on `oxijolt-sys` 1.6.0+jolt-5.6.0 with `prebuilt` and `cross-platform-deterministic`, single precision, and builds it with `JOLTC_PREBUILT=require` as the repository default and the pinned SHAs recorded beside [D8](../../docs/DECISIONS.md). Linux, Windows and macOS link that prebuilt. [NOTICE.md](../../NOTICE.md) names joltc and `joltc_ext`. The vendored-fork fallback is beside [D8](../../docs/DECISIONS.md). The safe `oxijolt` crate is not a dependency. The crate root denies unsafe. The `native` module allows it, and every unsafe block has a `SAFETY` comment covering ownership, lifetime, threading and bounds. A test creates one physics system and drops it, and records Jolt 5.6.0 (`e77f175595e64cb44218cc9d9d56fc365ad0e36a`) and joltc `886e088675bae3a086f8318c7803f8ee962c2f2c`.

Physics triangles follow PrimMesher and Meshmerizer ([D109](../../docs/DECISIONS.md)).

## Heartbeat and the physics thread

Ports the Jolt module's substep accumulator (P3.0b): a heartbeat adds its time and returns how many fixed steps to run, at most 16, and time past that cap is dropped and reported as `physics.steps-per-frame`. P3.2c reads `[Jolt]` into `JoltConfig`. P3.3 runs the heartbeat on a physics thread: the frame passes the region's ini to `Physics::start` and posts one heartbeat on a one-deep path served before `physics.request-queue` (256), then reads the pose from that reply. P3.64 places the drop box only on the stock scenario and caches the pose read after the backend step. An ordinary region leaves that box absent. A zero-step reply keeps the cached pose. Removing the box clears that cache before the next heartbeat, and a body put in the slot before then is not the drop box. The pre-contact samples are that read, compared with the drop recording. Avatars stay on the stand-in until P3.76. A caller past that queue is refused and does not wait. A sample during the step waits for the post-step pose. Shutdown answers queued callers without joining the thread.

## Configuration

The running region passes its ini, so `[Jolt] PhysicsStepRate = 0` takes one step (`JoltScene.cs` 464–470) and a `[Startup] physics` value other than `Jolt` logs one warning naming the setting and the value, and the region runs Jolt ([D110](../../docs/DECISIONS.md)).

## Console commands

P3.27 records the twelve `jolt` command names, capacity text and metrics text from fixed counts. Process RSS and the process thread count are masked. `charframe` keeps its deadline after the jump-trace flag clears. A duration token with leading and trailing spaces parses as that integer. Metrics text lists every region it is given, one row before the process sum, and stops at `physics.metrics-regions`. A body query is a later row. No command is added to the Ferroan console.

## Prim shapes

P3.7a extrudes one cut box's profile and path rings and indexed triangles from PrimMesher, exact, and vertices and triangles stop at `physics.prim-points`. The ray through the cut is P3.67.

P3.7b extrudes the uncut straight box, the equilateral prism and the circle on that straight path. `CreateCylinder` is a tube and is not that mesh. High detail on that straight path reads the 24-side angle table and keeps the closing vertex. P3.68 extrudes a circle and a square on `Curve1` with path scale Y 150, the torus hole `CreateMesh` stores, and `CreateSphere` on that same circular path. A closed path does not flip the end caps. High detail on that path uses the same 24-side table: a torus keeps 25 outer vertices. P3.69 adds the inner ring for `ProfileHollow` 27500: a straight box, that box with `ProfileBegin` 9375, a circle with a square hole, and that torus. A hollow profile has no centre. The straight bottom cap still flips. The closed torus does not. A square outer profile with a circular hole stitches the heavier inner ring. P3.70 sweeps path scale, shear, twist and a path cut on the box, and skew, radius offset, revolutions, twist and shear on the torus. A circular path flips its first layer when taper, skew, twist or radius offset is set. Shear and revolutions do not flip it. Both circular tapers are clamped to ±0.999 before that path is built. P3.9 names the sector and span candidates of that swept profile. A circle with a square hole is one of those profiles.

P3.10a samples a sculpt map at LOD 32: an asymmetric plane, a 64×64 sphere, a resized torus, a 256×256 plane scaled four to one, a 257×257 plane whose nearest sample steps left on an exact pixel boundary, a 326×148 plane whose forward scale keeps source column 163 and the 148×326 transpose, a 934×48 plane whose column 116 is source 467, mirror, invert and a missing image that stays a box. A fine split past 64 cells is coarsened. Materialising a split past `physics.prim-cells` is refused. The cook is P3.71.

P3.11b selects a hull list, one hull or a triangle mesh from the asset and records the backend calls. A prim cooked as cells is volume-selected and waits on the matched build. P3.11b validates the extracted triangle mesh before cooking any asset hulls. A refused child is skipped, and compound completion releases the intermediate handles.

The mesher reads the protocol domain and no wider: `profile_sides` and `hollow_sides_for` pick 3, 4, 6, 12 or 24 sides at any LOD, `profile_range` keeps the cut within 0..=2π, the `i8` twist bytes keep each `add_twist_steps` arm at 29 steps so a straight path walks at most 60 nodes, and the circular arm stops at 256 layers. Vertices and faces stop at `physics.prim-points` before the buffers grow. The sculpt sampler takes a source whose length is `width * height * 3` and halves it until the destination fits, so a destination never passes its source. The Q402 findings fed the private ring builders and the sampler values outside that domain; the saved inputs and the domain walk are in [docs/found/Q402.md](../../docs/found/Q402.md).

## Bodies

P3.5 creates a body asleep. A physical body wakes on the next simulate unless it is selected, and a selected body stays kinematic. Volume detect is the sensor layer. A phantom touches terrain only. The step reads pose, activation and raw contact from the backend. Zero elapsed steps drain pending activation and leave the body where it is. Each elapsed step calls the backend once. The live set stops at `physics.max-bodies`: a full table is refused and a removal frees the slot. In the recorded scene a solid stops above the slab, a phantom crosses, a sensor scores each distinct overlap across that heartbeat, without a script subscription, and the same pair in a later step is one score. A selected body stays put.

P3.65 records three boxes falling under the gravity law before contact. Buoyancy 0, 0.5 and 0.977 store 0, 0.5 and 1.

The stored-1 box stays on its start pose. The other two stay inside 1 mm and 0.01 m/s of free flight. The free-flight checks run the recorded beat counts at the recorded rate; the Q402 findings fed them raw `u32` counts whose product saturates the loop at `u32::MAX` steps, and no packet, asset, row or script call reaches them.

P3.40 runs that toggle on one body. Physical off and on allocate a new id at the same index. Phantom and volume detect keep the id and change the layer. The same body reads the backend sensor bit: clear, then set, then clear again when volume detect is turned off. A recreate copies that body's orientation and its angular velocity. Turning physical on again puts that spin on the new dynamic body. The phantom steps through the slab. Handles, layers and stepped positions match the recording. The sample below the slab stays inside 1 mm and 0.01 m/s of free flight from the phantom snapshot.

P3.41 records an uncut resize and a sphere reshape whose mass follows, a size hold that leaves the physical flag set, and a later size that lets the box fall. That fall stays inside 1 mm and 0.01 m/s of free flight. `NONE` reports physics cost 0.

The physics worker applies uncut resize and sphere edits to the existing native body. It measures welded child extents from their current root pose. A fitting size releases motion once independent and selection holds are clear. The actor keeps the independent hold and its saved linear and angular velocities across a physics toggle. Releasing it while static discards the saved motion. Nonuniform spheres use cooked prim cells on physical bodies and triangle meshes on static bodies. The scene part reads the actor’s shape count for its physics cost.

## Edits, riders and keyframed motion

P3.42 routes position and orientation edits through the physics worker. A native oriented-box query finds resting dynamic bodies and avatars. With MovedPrimsCarryRiders enabled, the worker keeps the actor target until the heartbeat calls MoveKinematic. The set remakes the body as kinematic and leaves that body at the old pose. The next heartbeat moves it, and the box wakes. The actor retains its supplied quaternion across zero-step heartbeats. The worker uses the supplied components for rider carry decisions and normalizes the rotation before it reaches Jolt, including kinematic targets ([D156](../../docs/DECISIONS.md)). The worker counts the current simulated step toward the half-second quiet interval before restoring the fixed support. A non-finite position is rejected. The repeated keyframed series is P3.49. P3.63 compares the stock drop's pre-contact samples with that free flight until the first land-start.

## Terrain

SetTerrain removes a held terrain body before creating the next one. A table already at its configured MaxBodies (`physics.max-bodies`, C# default 65536) stores nothing, counts the failure and leaves the terrain missing. An open table stores the body, and a second call still holds one.

## Turning physics off and on

P3.58 records an interval with physics disabled. The constructor reads the stored `DisablePhysics` flag, then region load sets `PhysicsEnabled` true (TB162, [D126](../../docs/DECISIONS.md)). The estate debug request stores the flag and, when the scene commands module is present, sets the physics key on the region frame. Without that module the worker keeps stepping. The viewer packet that delivers the request is not decoded on this row. The console key parses `true` or `false` after trimming whitespace and NUL, and leaves the flag when the token does not parse. The region frame applies that flag: while it is clear the heartbeat is not posted, scheduled object and presence updates still run, and a pending ray and the pose stay. That frame is not one physics step. A sample still reaches the worker. A separate scene that was never disabled does simulate.

P3.59 turns physics back on through that same estate request and the same console key. The next simulate answers a queued script ray and inserts a queued body before the step, then advances the pose the off interval kept. A failed heartbeat leaves both queued.

P3.74 writes that dilation into the object-update and terse-update region words with FloatZeroOneToushort. The value is the physics heartbeat's dilation window, which starts at 1. A disabled frame does not publish a new sample, so the viewer feed keeps the last word.

## Controllers

P3.47 steps a move-to-target, a hover and a ground repel from the pose at the start of the step. A cancelled repel leaves the velocity it was given. Settling at the hover height turns gravity off. An off-grid height is the supplied ground, not a terrain sample. A ground hover samples the shared, padded region heightfield at the current position and at the position the slice will reach, and zero script acceleration divides that rise plus the move by the damping. A side past 4096 m or a non-finite terrain sample is refused and the controller already on the body stays. This is not vehicle hover. The same laws run on one physical body: a move, a cancel that restores gravity, hover and repel at two heights, a grab that suppresses hover, a grab that damps an existing spin, a hover-only Second Life spring, a move held until the box is at rest, and the physics worker running that controller between collision slices. The controller belongs to the addressed body and is dropped when that body is removed. A water hover uses the water when that water is above the ground, and the speed cap keeps the sign of the requested velocity. An idle controller keeps a sensor pair for the whole heartbeat and publishes it once. The step listener's body access lasts only for that call.

## Crossings

P3.56 puts a failed crossing 0.5 m inside each region edge and 0.2 m higher, zeros linear velocity and unparks. A parked body is restored, and that restoration also zeros the body's angular velocity. A missing parked body keeps the clamped pose and is a rebuild request; this row does not cook it. The actor's cached angular velocity stays. An out-of-bounds prim keeps X and Y, clamps Z between -100 m and 100000 m and zeros both velocities. A crossing that succeeds is Phase 4.

## Vehicles

P3.19 stores the vehicle type, the documented and legacy presets, and script parameter changes for both behaviour modes: the region's configured clamps, the per-axis times, and flag add and remove. A new controller already holds the None preset. A clamp boundary keeps positive zero. It does not step a body. The replay is P3.20a.

## Avatars

P3.13a1 ports the avatar capsule, mass, jump latch, movement intent and marker descriptor from `JoltCharacter.cs`, `NonFiniteGuard.Ok` and `CharacterDesc.Default`. Marker visibility after the bind is P3.13a2.

## Region scene

P3.3c gives the physics worker a persistent region scene. The worker installs terrain and boxes, advances them from ordinary frame heartbeats and publishes dynamic-body samples. The drop replay follows that path through: Initialize, the heightfield, the box, the body and `Update2`, in the order Pin9 calls them. Both stored drop fixtures match bit for bit on linux-x64; other hosts compare free flight bit for bit and stop at the landing, because the rebound goes through the platform logarithm (D150). The drop scene and the body-flags world install one process-wide contact-proc table; each listener's user data is a tagged sink (the drop's material law or the body-flags contact log) that the callbacks check before use. P3.3d casts `RayCast` and `RayCastAll` on that scene. The off-grid rest ray and the three analytic-envelope rays match bit for bit. P3.2b throws the resting ground and platform boxes on that same scene with the harness lift, a non-push `AddForce` before the lift heartbeat, and the first awake sample is the recorded wake. P3.2d pads the slope and the hill as `SetTerrain` stores them and casts the nine hilltest rays, the hill's off-grid point and the ray under the settled slope box on that scene; every hit matches the recording bit for bit.

The region contact listener reads the gravity factor of each dynamic body through the native no-lock body interface during the step. Static and kinematic participants contribute zero gravitational pull to the bounce. The worker creates that scene from the region's `[Jolt] Gravity` and `MaxBodies`: the system's gravity and the contact law's pull use the configured gravity, the Jolt body table is the configured size (65,536 when 0), and the terrain holds one slot, so a box past `MaxBodies - 1` is refused as `physics.scene-bodies`.

The physics worker exposes closest and all-hit scene rays over its persistent region. Each hit carries the retained body handle and the caller's user data. Ray collection removes coincident hits before applying the caller's output length.

## Camera rays

P3.17 queues the viewer camera ray (origin, direction, length) on the physics thread. Each heartbeat casts the queued rays against the worker's region scene with the AllPrims filter before the step, keeps the closest hit, and leaves requests past the configured budget for the next heartbeat. A request past 256 is a miss and is not queued. The scene frame runs `checkCameraCollision` after each kept `AgentUpdate` half, hands the ray to the worker, and after each heartbeat runs the presence callback and sends a changed constraint plane to that viewer.

The camera queue reads `CameraRayBudgetMs`, `RayCastMaxHits`, `RayCastMaxTestedHits` and `RayCastSimulatorBudgetMs` when the physics worker starts. A zero budget replies immediately. Each heartbeat casts the current request, reads a monotonic clock and leaves remaining requests queued once the budget expires. The cast follows Pin9 `CastAll`: the direction is normalized, the ray is clipped to the region widened by 8 m, and `RegionScene::ray_cast_limited` runs `RayCastLimited` (`JPH_NarrowPhaseQuery_CastRay2`, convex shapes not solid, the closest hits kept with an early-out). Depth is measured from the caller's start. The cast's own time limit starts once it holds the native lock, and its kept hits are sorted with a port of .NET's unstable `Span.Sort` (`net_sort.rs`), as Pin9's `SortByFraction` sorts them. Bodies in the create-time step owner's `FlagWorld` are not in that scene and are not hit.

The scene frame (`frame.rs`) calls `checkCameraCollision` (`avatars.rs`) when an `AgentUpdate` keeps its movement or camera half: an avatar in mouselook, a camera closer than 0.1 m or 20 m or more away clears an active constraint with the far reset, a move of less than 0.2 m on every axis of both the focus point and the camera casts nothing, and one ray per viewer is in flight. The run loop passes new rays to `Physics::camera_ray` and, after each heartbeat, hands each answered reply to `RayCastCameraCallback`, whose changed plane goes out on that viewer's feed.

The frame puts restored and rezzed prims into the worker's region scene under their local ids: when it starts, before the first viewer attaches, and after each edit, rez or delete, `StoredScene::physics_prims` makes the bodies `SceneObjectGroup.ApplyPhysics` would (a part that gets an actor, at its world pose), and `Physics::sync_scene_prims` removes the root's old bodies and places the new ones. The shape is `CookPrimShape`'s: an uncut box, sphere or cylinder is analytic; another profile part, a straight half-circle (a half cylinder) included, is the mesher extrusion (`prim_rings`), cooked as a static triangle mesh, convex cells for a physical part, or one hull for a CONVEX part; a mesh or sculpt part is its bounding box, since the scene holds no assets.

A volume-detect part is a sensor body on the sensor layer. Every body takes its part's friction and restitution. A lone physical part is a dynamic body on the dynamic layer, as `JoltPrim` makes it: created asleep, woken at the top of the next heartbeat, with the part's density, its gravity modifier and buoyancy 0, so the scene steps it and a camera ray meets it where it has fallen. A physical linkset is welded as `RebuildCompoundNow` welds it: each part is placed, then the children's bodies leave and the root's body becomes one dynamic body of a static compound (the root's shape at the origin, each child's at its place in the root's frame, each with its local id), whose mass is the parts' volumes times their densities. A ray that hits a child reports the child's local id, and a contact uses the struck part's own material. Removing a welded child takes it out of its root's list and rebuilds the root from the parts left, at the root's current pose and velocity, as `UnlinkChild` and the next `RebuildCompoundNow` do; with no child left the root is a lone body again.

The frame does not read the stepped pose back yet, so the viewer still sees the stored pose. A root whose parts would make the bodies it already has keeps them, so a name or description edit does not put a falling body back; a change of friction or restitution alone is applied to the live body; any other change replaces the root's bodies at the stored pose. Body handles reuse freed slots one generation on, as Pin9's `HandleTable` does. A ray the worker answers at once (the backlog miss) runs its callback at once, so the frame never holds more unanswered camera rays than the worker can queue, including while physics is off; the queued ones are cast on the first heartbeat after physics comes back.

A completed camera callback updates the controlling viewer’s constraint in the frame. The frame checks the addressed part, suppresses repeated planes and sends the hit or reset plane through the viewer’s reliable task outbox.
