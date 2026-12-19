# Jolt config oracle

`cargo xtask jolt config` writes `fixtures/jolt-config/`.
`cargo xtask jolt config-verify` reads those files again and requires the same bytes.

`cargo xtask jolt file` writes `fixtures/jolt-file/`.
`cargo xtask jolt file-verify` reads those files again and requires the same bytes.

The config command calls `JoltConfig.FromConfig`, `EffectivePhysicsStepRate`,
`EffectivePresets` and `JoltScene.TestCommandsEnabled` on the pinned Jolt
module. The file command calls private `JoltScene.NoteDilationSample`
(`JoltScene.cs` 2928-2942) by reflection on `new JoltScene()` and reads the
private dilation fields back. It does not call `Initialise`. It also compiles
`JoltCharacter` and writes `fixtures/jolt-file/character`. It calls private
`CreateMeshFromPrimMesher` and writes `fixtures/jolt-file/mesh`. It calls `CookPrimShape` for a hull list, one hull and a triangle mesh and writes `fixtures/jolt-file/cook-select`. A prim cooked as cells is recorded as waiting on a cooked volume. It calls `RaycastWorld` for the viewer camera queue and writes `fixtures/jolt-file/camera`. The queue's budget case records both sides of the wall-clock window: phase 1 answers one ray under the 1 ms budget a spin makes binding and leaves two queued, and phase 2 raises the scene's budget past anything a run takes, so the deferred rays are answered in the next Simulate whatever the host's speed is (docs/found/Q689.md). The viewer constraint plane stays pending. It calls
`TryGetPrimProfileRings` for one cut box and writes `fixtures/jolt-file/rings`.
It calls the same method for an uncut straight box, an equilateral prism and a
circle on a straight path, including that circle at high detail, and writes `fixtures/jolt-file/straight`.
It calls the same method for a torus, a square tube on that hole and
`CreateSphere`, including that torus at high detail, and writes `fixtures/jolt-file/circular`.
It calls the same method for a hollow box, that box with `ProfileBegin` 9375,
a circle with a square hole, a square with a circular hole, and that torus with `ProfileHollow` 27500, and
writes `fixtures/jolt-file/hollow`.
It calls the same method for a tapered box, a twisted box, a sheared box, a
path-cut box, and a torus with skew, radius offset, revolutions, twist or
shear, including that skewed torus with path taper X +100 and Y −100, and writes `fixtures/jolt-file/sweep`.
It calls `PrimHullCells.CandidateCellCounts` and the private profile and path
splits for a box, a cut box, a hollow box, a circle with a square hole and a hollow torus, and writes
`fixtures/jolt-file/cells`. It does not cook a hull.
It builds `SculptMap` and `SculptMesh` for an 8×8 plane, that plane inverted and
mirrored, a 64×64 sphere, a 128×128 torus and a missing image, and writes
`fixtures/jolt-file/sculpt`. SkiaSharp 4.157.0 samples with nearest filtering
(the version Pin10's Meshing requires; the file job runs against the Pin9
clone with the same package reference and its sculpt bytes did not move).
Ferroan does not link SkiaSharp. JPEG 2000 is not decoded.
It calls `CrossingFailure` and `LeaveOutOfBounds` and writes
`fixtures/jolt-file/crossing`. The vehicle variant (Q204) calls `CrossingFailure`
on a prim whose `_vehicle` is the split-test rig's controller and writes
`motor-stop.txt`: the controller's words before the call, after it and after the
host's next Update, for a deferred host, a host that does not defer, an InWorldz
car banked by its roll and a prim that is not crossing. The recording backend
accepts the ordinary restore's own body calls under its crossing flag, and the
vehicle restore's additional ones (friction-min, allow-sleeping, continuous
collision, activation) under a vehicle-restore flag only the vehicle capture
sets, so the ordinary crossing capture keeps throwing on them. It calls `VehicleController` type, preset and
parameter mutation and writes `fixtures/jolt-file/vehicle`.
It calls the pinned `VehicleController` step path through the split-test rig,
with the body reads and writes logged in order, and the saved vehicle's two
flag words (`RestoreFlags` and `RestoreFlagsOverPreset`, read back through the
private `_props`), and the hover spring and its up-only crossing and
fall-through, InWorldz's hover law, the vertical attractor with banking, both
mouselook paths, the rest rule and the hold, the linear motor's offset turn,
the motors carried across a region border, the boat ground drag, the sled's
slope assist, InWorldz's motor-height rule with its rays hitting and missing,
Halcyon's cut of an engine-side velocity spike, and the failed crossing's motor
stop in the pin's own state-queue orderings — the queued stop reported off at
once and landed at the next Update, the stop that acts at once, the motor set
that runs after a queued stop, the motor set a queued stop drops, and the
banking pair an InWorldz car's stop zeroes — and writes
`fixtures/jolt-file/vehicle-step`. Its hover-flag cases (Q163, P3.21a) inject the
pin's own course heights, `Course.Ground` 25 m and `Course.Water` 20 m
(`Harness.cs` 385-389), set the four hover flags and the hover parameters through
the controller's own processors, and record the target the pin's private
`HoverTarget` computes — read by reflection, as the torque case reads
`AddTorqueImpulse` — beside each run's final state, so the replay compares the
port's own choice of height with the pin's and not with a transcribed number.
They are the four flags, the both-set pair, the global height winning over both,
`HOVER_UP_ONLY` above and below its height, the row's named critically damped
settle at the pin's own numbers — its 25.52 m start is `AddBoxOnGround`'s box
centre, `Harness.cs` 599-603, which the fixture's `source` line records beside
385-389 — and InWorldz's two. Every case keeps its body
above the injected terrain: the pin's `BeginUpdate` ground-penetration lift
(`VehicleController.cs` 1062-1088) samples it before the hover does and answers
for the hover when a body is under it.
Its attract cases (Q164, P3.21b) tilt the balloon the scenario's own 30 degrees
on its own axis — `AttractTilt`, `Harness.cs` 1607 — before the rig's first
Update, the scenario itself releasing the tilt at 2 s (`AttractStart` and
`Tilt`, `Harness.cs` 1611 and 1613-1620), with the scenario's effective
attraction and buoyancy restored through the controller's own processors, and
let the attractor alone right it over the recording's own 30 s as the channel's
1350 Updates: roll then pitch, under both behaviours. The two InWorldz cases
carry the state Halcyon's law holds between steps — the escalation factor, the
dormancy clock and the last vertical angle — and the two Second Life cases
carry none of the three, which is the row's behaviour switch recorded; every
hash differs between the behaviours and the axes. The provider path
is not recorded: its `OnStep` needs the engine's native `StepBody`, which is
not built; the `vehicle_body.rs` unit tests log the ordered reads and the
write-back of one whole collision step instead.
It calls the `jolt` console formatters, the `charframe` handler and the three
terrain probes (`terraintest`, `probe`, `heights`) through the pinned
`HandleJoltConsole` against a recording `RayCast` stub and a recording
`ITerrainChannel` stub, and writes `fixtures/jolt-file/console`. Process RSS
and the process thread count are masked. Every cast and heightmap read is
recorded with its parameters and cell, so a different order, filter,
parameter or rounding cannot match.
It constructs a `Scene`, calls the estate debug handler and the console physics
key, and runs one `Update` with physics off and one `Update` on a separate scene.
It writes `fixtures/jolt-file/physics-enabled`. The same capture turns
physics back on through the estate request and through the console key, and
the next `Update` drains the held ray.
It calls `HalcyonBasicForces.MoveToVelocity`, `HeightAbove` and `Hover` and writes
`fixtures/jolt-file/targets`. It does not start native and it does not sample terrain.
It calls the pinned `AvatarStatus` through `HandleJoltConsole` over real
`JoltCharacter`s the pin's own constructor built and a scripted terrain
cast, and writes `fixtures/jolt-file/avatar-status`: the console text and
the per-avatar `RayCast` log, including the one cast the `!nan` gate at
826 skips.
It calls the pinned `VehicleStatus` through `HandleJoltConsole` over prims
whose controllers the pin's own constructor built over a counting mirror
body, and writes `fixtures/jolt-file/vehicle-status`: the console text and
the prim, controller and water state the handler read. The handler makes no
backend call and touches no body, and the capture fails if either happens.
A later row can add its own fixture in this producer. The producer compiles the Jolt
project, so the Pin8 files that project contains are the files those rows name.

Neither command copies those sources or loads joltc. The physics-enabled capture
constructs a `Scene` and runs `Update` in process. It does not call
`JoltScene.Initialise` and it does not start the region server. The
project references the Jolt project and the Meshing project so each call
is that module's own method.
Build output goes under `.scratch/jolt-config-oracle/`. The pin is the
`OpenSim-Tranquillity-jolt` row of `docs/REFERENCES.md` (Pin9, D157), not the
main Tranquillity row. `cargo xtask jolt` checks it out from
`FERROAN_REF/OpenSim-Tranquillity` (or `~/Git/reference`) into
`.scratch/oracle-sources/OpenSim-Tranquillity-jolt` and passes that clone as
the MSBuild property `FerroanTranquillity` and as `--reference`. The shared
checkout stays read-only. The project sets `UseSharedCompilation` to false. Temporary ini files for the
synthetic config cases go under `.scratch/tmp`.

Synthetic config cases are ini text. The shipped case loads
`RegionServerDefaults.ini` and `RegionServer.ini.example` from the pin with
Nini, the same files the region loader reads. Ordinary tests compare the
committed results. The shipped case runs when the pin is present.

The file fixture is one ordered call list on two scenes. Scene A stores a 1
second step, ten 0.5 second steps and a 0.25 second step that wraps the
11-wide window. Scene B stores a 1 second step against one stopwatch tick, so
the dilation stays 1. Gap ticks of one frequency are exactly one second. A
one-tick gap is written as `frequency_divisor` because that quotient follows
the machine clock; the producer checks the stored double against
`1/Stopwatch.Frequency` and records the dilation float from `_timeDilation`.
Exact stored ratios are 1, 0.75, 0.625 at sample 3 and 0.5625 at sample 7.
The Rust test checks the fixture's structure and pins all twelve scene A
dilation values. `DilationWindow` replays the ratio. The same command calls
`Simulate` and the reporter's FPS transform for both `Normalized55FPS`
settings and writes `fixtures/jolt-file/stats`. A successful simulate
contributes 1. Eleven frames in one second show about 55 when the scale is
on. `SimPhysicsStepMs` stays 20. Ordinary check does not call the reporter.

The same file command calls internal `CookPrimShape` (`JoltScene.cs`
1229-1259) by reflection on `new JoltScene()` and records the constructor
the fast path chooses. A box, a sphere and a cylinder are each cooked once
static and once dynamic. The cylinder case is circle profile and straight
extrusion; `PrimitiveBaseShape.CreateCylinder()` is not that shape. The
recording backend stores the half extents, the sphere radius, or the
cylinder half height and radius. It does not call the native constructors.
A non-uniform sphere is `bbox(fallback)` with one box constructor, because
the mesher is null. `analytic_shape` replays the fast path and returns
nothing for that ellipsoid. The stock drop asset kind stays `analytic-box`.
Mass and a ray are on the stock harness recording, in
`fixtures/jolt-record/analytic-envelope.txt`, not in this no-native fixture.

The same file command calls public `SetTerrain` (`JoltScene.cs` 3552-3613)
on `new JoltScene()` and records the `(N+1)` field that method stores. The
backend records the span, the sample counts and the scale, and does not cook.
A 256 by 256 map becomes 257 by 257. The fixture stores a SHA-256 of those
little-endian output floats, the dimensions, and the edge and corner bits.
Smaller maps stay literal. The far edge repeats the last real sample.
Non-square maps pad to `max(width, height) + 1` by that same repeat. A side
past 4096 m reports `terrain.edge` and does not reserve the square.
A short map, a null map and a zero region size leave the field unset. Gravity,
prim damping and the `1/11` s step are the stock drop recording's bits.
`pad_heightfield` replays the fixture. This row does not compare a cooked ray.

The same file command calls `JoltCharacter` capsule, mass and stand-half,
`DesiredVelocity`, the jump latch and the ground flags through
`ApplyCharacterState`, and records the `CharacterDesc` a stub backend
received. The samples are those method results. A finite footprint keeps a
radius of at least 0.2 m. A constructor size that is NaN or infinite is
recorded by bits, and a 5e6 m footprint hits the 0.05 m half-height floor.
The replay compares NaN as NaN because the default NaN's bits are
platform-defined. Only `fixtures/jolt-file/character/result.txt` has NaN
results (capsule rows 21-24, size row 50, buoyancy row 57). The heightfield
fixture stores a NaN payload as hex bits.
`fixtures/jolt-file/gravity/matrix.txt` records a passed NaN payload by
bits. The note-dilation, config and drop replays stay bit-exact. `note-dilation/wire.txt` records `Utils.FloatZeroOneToushort` of each stored ratio.
The default mass bits match `DefaultAvatarMass`. Walk and run leave Z
unscaled. Flight ignores always-run, for both signs of Z. The latch clears
when vertical velocity is above 0.5 or the avatar is not supported.
`KeepInRegion` records an allow-outside return, an invalid character and a
256 by 128 region. The descriptor's user data is the value the query marker
would copy; the body is not created. Heartbeat and native code are not
involved. A ray that would see the query marker, and the body-cap miss, wait
for the bind. The matched-native trace waits for the upgrade. The gravity
scale inside `StepCharacter` is not invoked; that multiply is P3.13b.
Default speed-factor and jump bits are the same bits as
`fixtures/jolt-record/drop/config.txt`. The capture still does not load joltc.

The same file command calls `HalcyonBasicForces.LegacyBuoyancy`
(`HalcyonBasicForces.cs` 103-104; cite lines 1-33) and `JoltPrim.Buoyancy`
and `VehicleType` (`JoltPrim.cs` 1784-1819, 2303-2332, 2755-2767 and
2794-2810). The prim is uninitialised, so its constructor does not cook a
shape. A recording backend stores `SetBodyGravityFactor` and ignores the
vehicle body's friction, damping, sleep, CCD and step-provider calls. The
0.977 boundary, a Second Life value that stays 0.98, the multiplier and its
clamp, a rejected non-finite value, a child write on the root and a vehicle
factor of 0 restored to the script factor are in
`fixtures/jolt-file/gravity/matrix.txt`. Water is not used. The Rust replay
compares every write by bits. Ordinary tests do not run this command.
The same file command calls `DispatchContacts` (`JoltScene.cs` 3253-3416)
and the collision sound gate, and writes `fixtures/jolt-file/collision`.
Prim actors are uninitialized. `IsBodyAwake` is the only backend call those
frames make. A merged substep scores 1 and keeps the first speed. An
unmerged pair scores 2 and keeps the faster speed on the first point. Held
terrain is sent again. A sleeping pair stays. Overflow sends a partial set
and ends nobody. Current nonempty callbacks are recorded before ends.
The same object pair is held inside 0.13 s and sent at
`0.13 - 1e-9`. A sound plays for `abs(speed) > 0.2` and `abs(speed) >= 0.2f`.
Bits `3E4CCCCD` play and `3E4CCCCC` do not. A second touch does not play.
Script events stay unsubscribed. Ordinary check does not dispatch. The
capture still does not load joltc.
The same file command calls private `CreateMeshFromPrimMesher` on
`new Meshmerizer()` and writes `fixtures/jolt-file/mesh/decode.txt`. The
triangle block is the old physics shape, then `physics_mesh`, then medium
LOD, then high LOD. `physics_convex` is a separate read and is not scaled.
At size bits `40000000 40400000 40800000` the four triangle blocks differ:
`40000000`/`40400000`, `40800000`/`40C00000`, `40C00000`/`41100000` and
`41000000`/`41400000`. A second submesh is `41200000` and `41700000`.
Convex corners stay at `00000000` and `3F800000`. A missing domain is ±0.5
(`BF000000`, `3F000000`) and ushort 32768 snaps to `00000000`. A hull count
of 0 stores 256 points. An offset of the string `12`, and a real offset of
11.5, both mean twelve bytes. A collapsed corner is not stored. `NoGeometry` is
skipped. A header that does not parse returns an empty mesh. A non-map, an
empty sculpt, a zero size, a negative offset after the header end, a bad
deflate, and convex with no triangle source return none. A bad convex
deflate keeps the triangle. The Rust replay matches those bits. The capture
runs before the final native proof. No body is cooked.

No native code is started. The fixture records the same proof at
`before_construct`, after construction and after the calls:
`JoltNative.s_loaded` is null,
`JoltNative.s_handle` is zero, `JoltPhysicsBackend.s_foundationRefCount` is
zero, and `joltc` is not mapped into the process. `EnsureLoaded` is the
loader's only write of those `JoltNative` fields. `Foundation.Init` runs only
from `JoltPhysicsBackend.Initialize`, which increments the refcount in the
same lock, and `Init` then calls `JPH_Init`. A zero refcount and an unmapped
`joltc` mean that call did not happen. The project reference may load the
managed assembly that references `JoltPhysics.Native`. Linking joltc is not
the test. `cargo xtask jolt generate` and `jolt verify` are the matched-native
wrapper (P3.0), not this producer.

`cargo xtask jolt record` writes `fixtures/jolt-record/`.
`cargo xtask jolt record-verify` runs the pinned harness again and requires
the same bytes. The recorder is `JoltRecordOracle.csproj` in this directory.
`JoltConfigOracle.csproj` does not compile it, and the recorder does not
compile the config or file sources. The config and file commands still do
not load joltc.

The record command runs `Harness.Run` in-process for the harness `drop`.
The samples are the harness `Sample` fields. `ToCsv` is not the trace.
The harness awake-body count is written as `awake_bodies`. `awake` is
`IsBodyAwake` for the dropped body after that step.
The heartbeat is `1/11` s (`RateHz` 11). `PhysicsStepRate` 0 is one step
per heartbeat, read from `JoltScene.Substeps` when that accumulator exists
and from `JoltScene.StepCount` when it does not. The host subscribes to the
actor and records collision updates. The stock drop attaches no step
provider. After the samples, events and step marks are stored, the proof
attaches `ScriptForceStepProvider` to the dropped box and replaces that
entry's `Provider` field with a recording wrapper. One extra simulate
forwards to the stock provider. The field is restored, and disposing the
attachment leaves no provider and no step listener. The wrapper does not
replace the entry: detach removes that entry by reference.

Each fixture records the native file name, size and sha256, the harness
commit, the heartbeat, the step count, the config, the warm-up count, the
body ids, the clock and the effective materials. Asset bytes, the cold
sculpt-cache result, the first heartbeat and a hash of each channel are in
the same provenance. `material_pins`, `use_defaults`, `shipped_config`,
`warm_up`, `simulator_prims` and `region_mesher` are read from the options,
`MaterialPins.Enabled` and whether the run installed a mesher.
`files_before` is the sculpt-cache count before the run. `provider_calls`
counts stock `OnStep` calls the seam forwarded. `first_heartbeat` is the
first heartbeat index the host observed. A wrong-clock file and a
wrong-collider file change one captured number each. Verify writes each
file over its channel and requires the tree compare to reject it. The
anchor is the pin's deterministic linux-x64 joltc (origin `Rebuilt`, 2,701,768
bytes, SHA-256 `27EFC48C…288B`); `JoltRecordOracle.csproj` imports the pin's
`JoltNative.targets`, which copies that file over the package's. The baseline
name is `det-886e0886-linux-x64`, which must equal `BaselineCheck.KeyFor` of
the loaded build. Any other native prints `SKIPPED` and exits 3, and that
result does not pass.
The command clears `JOLT_HARNESS_PHYSICS_RATE` before it builds the harness
options. After the drop and the analytic envelope, it initialises a backend
with `MaxBodies` 16, fills that table, and calls `SetTerrain` twice. Both
calls leave the terrain missing. A second backend with room stores the
terrain body. That text is `terrain-refusal.txt`. It then writes `targets.txt`: one physical box through a move, a cancel that restores gravity, hover and repel at two heights, a grab, a grab that starts with spin, a hover-only Second Life interval, and a move held until the box is at rest. The physics worker runs those collision slices. The same command writes `grab.txt` (`GrabOracle.cs`), P3.43's recording: two airborne drags through the core grab handler and its release — a side drag and a lift — each released as the cursor stops and watched coasting. Each beat carries the command the core gave before the step and the state after it; the anchor comes from the actor's first target, read back rather than recomputed. The same command also runs one harness scene for create-time body flags and writes `body-flags.txt`: a static box, an inert physical box, a phantom falling through a static box, a volume-detect overlap with no collision subscription, the next heartbeat while both boxes remain inside, one heartbeat whose second box starts at 37.76 m and leaves during the step, and a selected physical box. The same command writes `scene-settings.txt` from three harness scenes with `[Jolt]` keys set: a 45 Hz drop under `Gravity = 0` and under `Gravity = -3.5`, and a `MaxBodies = 2` table given terrain and three boxes. The ground height is the recorded flat course. `hover-ground.txt` records one box on a slope: the spring reads the ground under the box and the ground one slice ahead. `hover-ground-east.txt` records that ramp transposed and the box moving east. The same command writes `angular-target.txt` (`AngularTargetOracle.cs`): one air box under the rotation look-at through fourteen phases — the Second Life 90 degree spring at strength and damping 0.2, a cancel, a strength under `MinLookAtStrength` that acts nothing, that same request raised to act, a switch to the InWorldz Halcyon law, the same law at a strength and damping outside its clamp, a switch back to the Second Life mode for the spring's timescale at a clamped damping above the strength and at an unclamped strength, and a script-written spin the controller is switched off under — each of the 157 samples carrying the pose, the gravity factor, the awake flag and the five plan flags, so a phase that acts and a phase that lets go are told apart by the recording and not only by the trajectory. `AngularTargetOracle.cs` is a recorder-only file; the no-native config project removes it, as it does the other harness recorders. The same command writes `mesh.txt`: the shared mesh-asset cache — two prims on one asset, one request, the second joining it; a prim removed or changed before the answer skipped by its own cook; a failed lookup holding its prim a box over the exact ten-minute retry window with one counted warning per asset; a tiny mesh and a run without the mesher never asking — over two harness runs, one with the region's mesher and one without. Each read starts the mesher's static decoded-mesh caches cold, as a fresh region process does. It does not patch the pin and it does not start a region. The same command writes `hull-cells.txt` (`HullCellsOracle.cs`): the volume bits of the five backend cook methods at Pin9, on the box, cut box and hollow box cells the cells fixture names, one unit-cube mesh, a two-hull linkset compound and its rotated variant with the child a quarter turn about Z. Each cell is cooked on its own and measured, then the cells go through `PrimHullCells.CookCompound`; the compound's index bits, wrapper flag, reference count and ordered child user data are read back through the backend's handle table, and every compound's native sub-shapes — the child count and, per child, the stored position, orientation and user data — are read back through the loaded joltc's `JPH_CompoundShape_GetNumSubShapes` and `JPH_CompoundShape_GetSubShape`, which the JoltPhysicsSharp 2.22.0 binding does not wrap, resolved against the one native the recording cooked on. Each cell case also records the real `PrimHullCells.Build` acceptance over the same rings (`PrimHullCells.cs` 123-171): the whole mesher mesh `CookMeshShapeCore`'s cellsWanted reads, its `MeshVolume` and its `AssessMesh` (trusted or the reason, the rim and the signed volume), then the set `Build` returns — the winning sector and span in degrees, the pieces and spans, the winning cells and their digest, the volume bits, the pairs cooked and the coarsened flag. The two Build-only cases are the cells fixture's competing shapes, the circle with a square hole and the torus: their parameters and the same `Build` acceptance lines, with no per-cell cook. The same command writes `scene-contacts.txt` (`ContactsOracle.cs`): the contact reports the backend's `OnContactAdded` and `OnContactPersisted` build at Pin9, from a watched drop, the same drop with no watcher and a tilted spin onto one static platform, each driven through `JoltPhysicsBackend` directly over 40 heartbeats. The `End` phase, which the dispatch rows carry, is filtered out, and every kept report records phase, the pair handles, the point on body 1 at manifold index 0, the normal, the relative speed and the impulse estimate as float bits. The same command writes `fast-body.txt` (`FastBodyOracle.cs`): a ball shot slow for three beats and then fast — 3 m/s, under its 0.075 m cast threshold per collision step, then 50 m/s over it — first against a thin solid wall and then against the harness's thin volume-detect slab, a second thin slab placed on the return beat's end-overlap window, and a phantom box on the path, each driven through `JoltPhysicsBackend` directly. Every beat records the kept report count, the ball's motion quality as Jolt holds it after the step, the backend's active body count and the sensor crossings raised so far, then the ball's pose, velocity and state flags, then the Begin and Persist reports the ring holds — so the speed-triggered cast's own readback, the sweep-raised begin the engine missed, the engine-caught return begin whose mark suppresses the sweep, the second detector's end-overlap skip and the phantom the layer check skips are all observable in the recording. The same command writes `prim-cells.txt` (`PrimCellsOracle.cs`): the hole two physical default-type prims (a cut box and a hollow box) keep on the rate-0 harness, the synchronous `RayCastAll` rays down them on the `Static|Dynamic` filter — side, middle, wall and the four corners, each over a span of three — the same cut box of shape type CONVEX whose one hull fills the hole, each actor's mass bits (`_shapeKind`, `_hullCount`, `_massVolume`, `_massFactor`), and on every shape line the material and rotation read back from the actor after its add (`density`, `friction`, `restitution`, gravity modifier and quaternion). The same command writes `resize-cells.txt` (`ResizeCellsOracle.cs`): a size change and a shape change on a hollow prim whose cells rebuild, in five cases on the rate-0 harness — one lone part, the same part welded as a child of a plain box root, a hollow root with two plain children welded to it in which the *root's* own `Size` and then its `Shape` change while neither child is edited, and two cylinder cases in which a plain 1 x 1 x 2 box has its `Shape` go to a cylinder and back — one as a welded child under a root that is never edited, the other as the compound root itself with a plain box child welded under it — each read at four phases (as placed, after the first step, and after each of the two changes). Every phase records the body handle and the InWorldz size hold, the motion type from the backend's own body record, `_shapeKind`, `HullCount`, `_massVolume`, `_massFactor`, `PhysicsCost` and `Mass`, what the actor's `CollisionWatch` derived from its collision updates, and four synchronous `RayCastAll` rays on the `Static|Dynamic` filter over a span of three: from the side, down the middle, down 0.4 m east of the middle and down the notch `ProfileBegin` 9375 removes. The third case casts its four around the root, because the root is the part that changes there: a shorter side ray across the root and its west child, the middle and the notch of the root's own cells, and one down the east child's wall — the part that is never edited, and the witness that the compound the root's rebuilds make carries it. The two cylinder cases cast their four around the part that changes in each — down through its centre, down 0.4 m east of its centre, and along +Y across its centre height — plus one down through the untouched part's own top (`rootw` in the fourth case, `sibling` in the fifth): the two down-rays answer an upright 1 m cylinder's cap where the 1 x 1 x 2 box's top face answered and its round shoulder 0.2 m inside the box's flat face on the +Y ray, so a re-cook that kept the old axis correction — laying the cylinder along world Y, a quarter turn off — moves every one of those readings, and the sibling or rootw ray is the witness that the rebuilt compound still carries the part that never changes. Each change is written as its own `part` line read back from the actor after it, so a replay re-cooks from the input the harness gave and not from a literal of its own. The same command writes `push-box.txt` (`ForcesOracle.cs`): the backend's forces and step listeners at Pin9 — a box pushed east through `ApplyImpulse`, the same push through the accumulated `ApplyForce`, a box spinning mid-air whose three rotation axes lock and fall edge-on, and two providers attached to a sleeping box that wake it and are then detached while it is still awake — each driven through `JoltPhysicsBackend` directly over the recorded heartbeats. Every beat records the box's position, velocity, angular velocity, orientation and awake flag as float bits, and the provider case records each provider's per-beat call count, so the providers' order, the per-entry active filter and the detach show in the bits. The same command writes `push-scale.txt` (`PushScaleOracle.cs`): the prim-level force paths of P3.45 on the harness channel — four settled wood boxes take one action each at t = 5 s on the rate-0 and the rate-45 scenes (the scaled linear push, the ordinary linear force, the angular push and the ordinary angular impulse, so the push scale and the heartbeat-over-step relation show in the bits), a free-fall box takes an ordinary angular request past `LimitTorque`'s cut and turns at the spin the cut aims for, and every state line records mass, pose, both velocities, orientation and the awake bit with the scene's `LastTimeStep` and `PushForceScale` carried per section. The same command writes `angular-lock.txt` (`AngularLockOracle.cs`): the six axis-lock and unlock controls of P3.44 and the cylinder mapping the axis correction gives, on the harness channel at rate 45 — ten airborne wood boxes, one per behavior (three free, three locked at setup, three unlocked at setup against a locked start, and one turning under the all-three lock taken mid-flight), and three cylinders proving the correction's mapping — one free, one with a lateral lock and one with the axial lock, all torqued about world Z — each box taking an ordinary-form 2.5 N·m torque at beat 1, the three unlocks at beat 2, and the freed impulses with the stop-spin lock at beat 3. Every snapshot beat records mass, pose, both velocities, orientation and the awake bit, and each section carries the setup lock bytes, the action plan and the timing words, so a locked axis's zero spin and frozen identity orientation, the stopped turn's hold, the unlocked box's freed spin and the axially locked cylinder's refusal while the laterally locked one turns exactly as the free one are told apart by the recording and not only by the trajectory. The same command writes `terrain-swap.txt`: the rest-ground box asleep on the flat field when `SetTerrain` (`JoltScene.cs` 3552-3615) swaps the lower field under the resting box and `SetWaterLevel` takes the water as its own input, with the terrain and shape handles before and after, a terrain ray before and after, the retained field's digest and edge, the reused body slot and the non-finite water refusal counter, and the post-swap heartbeats. `TerrainSwapOracle.cs` is a recorder-only file; the no-native config project removes it, as it does the other harness recorders. The same command writes `avatar-pushes.txt`: not a scenario — the pinned backend driven directly, initialized with the push cap and the recovery set explicitly, recording what the pin's `ApplyPushes` returns and writes for ten vectors under three caps (5, 0 and NaN), every field as float bits.

The same command writes `convex.txt` (`ConvexOracle.cs`): one explicit convex hull at rest, a physical cut-box part of shape type CONVEX — `CookAsHull` true and `UseHullList` false, so `CookMeshShapeCore`'s last branch cooks `CreateConvexHullShape` on every mesher point at `MeshLod` 32, one hull, kind `hull(mesher)`. The recording names the mesher's vertex count, the hull's volume bits and the body's mass bits (the hull volume times the SOP density scaled by 0.01, floored), then the rest: the sleep heartbeat, sample and time, the sleep pose at the recorded rest height, zero velocity and angular velocity, the end pose that equals the sleep pose, and that the hull slept at 42/11 s, inside the run's deadline (a second within its end). The single-hull fallback after failed cells (P3.72) and the default-type cut (P3.9) are not cooked here.

The same command writes `keyframed.txt` (`KeyframedOracle.cs`), P3.49's channel: eight `Harness.Run` scenes at `PhysicsRateHz` 45 and `RateHz` 11, `MovedPrimsCarryRiders` on, one non-physical 4×4×1 box at (128, 128, 25) over flat field and no rider, because support and riders are P3.75. The runs are a glide whose position sets are 0.2 s apart, a track whose sets are 0.05 s apart, a track whose seventh set is ten times the others so the mean of the last speeds under-reads it and `KinematicFollowBand` holds the body that far from the pose, a jump whose last set is across the platform, a track whose eighth set is followed by a half turn about Z past `MoveJumpAngle` — exactly representable, so both sides compute the same angle — which the series takes as a jump, puts the body at the pose with the new orientation and no velocity, forgets the window and goes on turned — its ninth set is ten times the others, so a mean that still held the pre-turn speeds would move the body somewhere else — the glide with one heartbeat that takes no step injected on the heartbeat whose sets began the series while its first pose waits — and the glide with a second burst of sets 0.8 s after its last one: the quiet time has ended the first series on a fixed body by then, so the burst's first set only repositions it and its second begins another series on a body of its own, which ends on a fixed body again, and the glide whose prim is made physical at 0.68 s and non-physical again at 0.85 s inside the running series, with one more set at 1.05 s. Those two times enter the windows of heartbeats 7 and 9, and `Harness.cs` 1910–1918 puts a heartbeat's inputs before its step, so heartbeats 7 and 8 step a dynamic body: `IsPhysical` recreates it, the body is made where the object is and at the velocity the actor carries — none, because no drain ever wrote one for a prim that has never been physical — and the series is kept, so toggled back it is kinematic on a body of its own at rest where the fall left it and the next set is only a pose it glides to. Equal sets land on the pose exactly, so the third run is what reaches the band. A beat is written before the heartbeat's sets and its step, so it reads what the last one left, and carries the steps taken, the steps in all, the covered time, `JoltScene.KinematicClock`, whether the body is kinematic, its `BodyHandle`, its pose, velocity and orientation, the actor position, and the prim's branch state (`_kinPending`, `_kinMoving`, `_segActive`, `_moveKinematic`, `_coasted`, `_speedCount`, `_moveGap`). The header carries the mechanism's constants read back off `JoltPrim`, so a rename or a retune shows as a diff. `RequireKeySeries` refuses a run that never goes kinematic, never remakes the body, never covers more than one step, never ends on a fixed body, or whose covered times do not add up to the clock, and `RequireTurn` refuses a turn run whose body never reaches the new orientation at the pose with zero velocity while the series goes on. `RequireRestart` refuses a run whose second burst never begins another series on a body of its own after the first ended on a fixed body, never moves the body on it, or never ends again: a move state that outlived the first series would route the burst's sets to a pose nobody steps. `RequirePhysicalToggle` refuses a run whose prim never goes physical inside its series and back, whose window ends the series, whose dynamic body carries the move velocity or is not made where the object is, whose toggle back is not a body of its own at rest, or whose body never moves or the series never ends after it. `KeyframedOracle.cs` is a recorder-only file; the no-native config project removes it, as it does the other harness recorders.

The same command writes `linkset.txt` (`LinksetOracle.cs`): a physical linkset of two uncut 1 m boxes over 16 heartbeats at 11 Hz and 45 physics steps per second, one of density 1000 and one of 500 turned a quarter turn about Z 1.5 m east. It walks the row's whole close in one timeline. The parts are added unlinked, so the first beat's state and the counts are a lone pair; the next beat takes its state, calls `child.link(root)`, and takes its state again, which is identical — the deferral — before the drain welds them and the root's body mass becomes the `LinksetMass` sum while each part's `Mass` stays its own. Three rays queued the heartbeat after the weld name the struck part on the compound: one down the root's centre, one down the child's, and one 0.6 m east of the child's centre, which meets the turned cube where an unturned one would be missed. The root is then given a Z spin four beats before a `delink`, and the recording carries the root's velocity and spin, the part's offset and the part's velocity after it, with `DelinkSpinTests.cs` 60–65's four rules checked in the oracle so a recording can never hold a delink that proves nothing. Every state carries the part's pose, rotation, its velocity and spin — for a welded child the cache the weld took from its body, which is what the pin's getters answer (JoltPrim.cs 1571–1573, 1594–1596) — both masses and its centre of mass, and every state carries the two live counts, so the compound's shape and its release are numbers. `JoltPrim` is internal at the pin, so `BodyMass`, `BodyHandle` and `IsWeldedChild` are read through the part's runtime type.


The same command writes `linkset-cyl.txt` (`LinksetCylOracle.cs`): the same walk over two uncut cylinders, the one analytic shape the pin cooks with an axis correction that is not the identity — `CookPrimShape`'s Circle-on-Straight branch sets `CreateFromAxisAngle(UnitX, PI/2)`, because Jolt's cylinder axis is Y and an SL cylinder's is Z (JoltScene.cs 1250–1259). The root is upright and of density 1000; the child is the same cylinder of density 500 tipped a quarter turn about X — a real change of axis, where a turn about Z would be a spin about the cylinder's own — 1.5 m north of it. Seven heartbeats at 11 Hz and 45 physics steps per second carry both parts lone, the deferred link, the weld, a Z spin on the root, the `delink` with its carry and the two beats after. Every line is `linkset.txt`'s format with one addition: a `kind box` or `kind cylinder` on each `shape` line, a cylinder's `size` being the prim's own X, Y and Z in metres with X equal to Y as the fast path requires. It exists because every part in `linkset.txt` is a box, whose correction is the identity, so nothing there tells a readout that applied a correction from one that never did; the recording found the readout answering the body where the actor answers its own cache until the first drain, one ULP off for a cylinder and exact for a box.

The same command writes `linkset-cells.txt` (`LinksetCellsOracle.cs`): a cut box welded under an uncut root, P3.12b's channel. The root is a 1 m uncut box of density 1000 and the child a 2 m cut box (`ProfileBegin` 9375) of density 500, 2.5 m east; the child is twice the root on every side so that the shared cook leaves it a *scaled* record over the unit cells, which takes no density at all, and only the weld's re-cook can give its cells one. Both are physical with buoyancy 1 on the rate-0 harness, and the child joins as a part of its own and is linked in Setup, so the first simulate's `DrainDirtyLinksets` welds it (`RebuildCompoundNow`, JoltPrim.cs 2070–2131): the child's body is dropped, `MakeShapePrivate` re-cooks its cells as a compound of its own at two metres because the densities differ (`CookPrimCellsCopy`, JoltScene.cs 1463–1495, taken at 1304–1309), and the weld writes each part's shape density (2106 and 2125) through `SetShapeDensity`'s hull-list path (JoltPhysicsBackend.cs 2721–2742) before the compound is built. The recording carries the lone states, counts and mass bits, the `GetShapeDensity` of each part's own shape before and after the weld (the root's the default 1000f throughout; the child's 0 on its scaled record, then the formula's 500f on the cells the re-cook cooked), the welded states and counts, the five backend `RayCastAll` rays on the `Static|Dynamic` filter with the terrain out — down the root's middle, down the child's cells, down the child's notch, down the gap between the parts, and head-on across both — and the oracle throws unless the weld happened, the `LinksetMass` sum equals the parts' own masses added exactly (`MassReadoutTests.cs` 99–137), the re-cook kept the cook's identity, the density is the pin's formula's, and each ray answered as the row's rules name: the hole stays open inside the compound and every hit names the body's user data and the struck part's (`ResolveChildUserData`, 2273–2284). `LinksetCellsOracle.cs` is a recorder-only file; the no-native config project removes it, as it does the other harness recorders. The evidence is [docs/found/Q143.md](../../docs/found/Q143.md).

The same command writes `toggle-cells.txt` (`ToggleCellsOracle.cs`), P3.40b's channel: three one-metre hollow-box prims (`ProfileHollow` 25000, tipped `(0.5, 0.5, 0.5, 0.5)`) placed non-physical at z = 40 over flat 25 m terrain on the rate-0 harness, one plain, one phantom and one phantom with volume detect, with `IsPhysical = true` on Heartbeats 1 and `false` on Heartbeats 5, so each part is read static, dynamic and static again across four heartbeats of fall. Every phase reads the actor cache, the backend body state and the cook facts (`_shapeKind`, `HullCount`, `_massVolume`, `_massFactor`), and two whole runs must agree byte for byte. `RequireToggleCells` refuses a run whose phase step, physical flag, layer or motion type is not what the re-cook and the P3.40 precedence give, whose cache is not at the placement before the fall and below it with a downward velocity and no sideways movement after, whose handle chain does not step one generation of the slot per recreate, whose body line loses the tilt, spins, or disagrees with its phase line's handle, whose recreated body is not where the object or the drain left it, or whose cells phase is not four cells that weigh something while its mesh phases are not one shape that weighs nothing at factor 1. `ToggleCellsOracle.cs` is a recorder-only file; the no-native config project removes it, as it does the other harness recorders.

The same command writes `cut-ray.txt` (`CutRayOracle.cs`): the P3.7a cut box — `CreateBox` with `ProfileBegin` 9375, size 2 × 3 × 4 m, non-physical — mesher-cooked into a static triangle mesh and cast on the llCastRay channel through `JoltScene.RaycastWorld`, the entry point the analytic and box recordings use and the one channel that had no cut prim. Three rays, each asking for one hit: through the opening into the notch the cut leaves, which meets the wall running from the ring's last vertex to the centre; the control on the same face outside that opening, which meets the face itself; and along the extrusion axis through the void, which nothing covers and which misses. The recording names the hit's consumer, position, normal and depth and the miss as `hits 0`.

The same command writes `materials.txt`: the four live setters on one rate-0 scene — both preset tables under both behaviours, the ignored out-of-range indices, the guards' refusals and clamps, a static part's stored density, a lone body's mass and gravity factor — and the sleep-and-wake cases: a static slab's new friction wakes the load resting on it, an equal pair wakes nothing, the struck child's preset writes its entry on the root's body and wakes the root, and a welded child's density defers the compound rebuild to the next simulate. The awake bits read the live activation state, because `IsBodyAwake`'s step-end cache lags one beat.
The same command writes `complexity.txt` (`ComplexityOracle.cs`): `[Jolt] MaxPhysicalComplexity` at Pin9, on both layers. The module layer drives a bare `JoltScene` the way `MeshShapesTodayHelpers.NewScene` builds one with the limit set — upstream's own complexity tests never use `Harness.Run` — and reads the count each shape keeps (a plain box, sphere or cylinder 1, a hollow box 4, a torus 12, a CONVEX hollow 1, a shape type NONE 0, and 1 for a hollow box that is not physical: its triangle mesh), the `ObjectComplexity` total of a linkset seen from the root and from a child, every trigger that can carry a compound past the limit — the end of building, the part made physical, a linkset built part by part, parts arriving one by one, a part linked into a physical object, a shape or a shape type change — each heard as the `(N of L convex hulls)` detail, the silent controls (at the limit, not physical, no limit) and the setting read back (the default 0, a whole number, a negative clamped to 0 with a warning). The framework layer runs real `Scene` objects with a `DispatchProxy` `IDialogModule` that records `SendAlertToUser`: llSetStatus and PRIM_PHYSICS through a child, a hollow group, a NONE part, the build tool's flag update, rez at and over the limit, region load, a sixth part linked into a physical group, a shape change that does not come back when the count drops, no limit, and the cost sums of an idle and a physical group. `JoltPrim` and `JoltConfig.FromConfig` are internal at the pin, so the counts and the object totals are read through the actor's public API and reflection. `ComplexityOracle.cs` is a recorder-only file; the no-native config project removes it, as it does the other harness recorders.

The same command writes `float-on-water.txt` (`FloatOnWaterOracle.cs`): P3.88's no-op, measured. The real compiled `SceneObjectPart.SetFloatOnWater` (`SceneObjectPart.cs` 3791–3797) runs against the harness's own `JoltPrim` actor — a part from the region-restore constructor whose `PhysActor` is the box's — with the call schedule the row names: 1 before the first step, 0 (the clear) at beat 10, 1 (the second call) at 20, 2 (a non-one int the pin's `== 1` conversion makes false) at 30 and 1 at 45 while the box rests, counted at run time (`calls_made 5`). The rest-ground wood box drops 1 m onto the flat 25 m ground over 66 heartbeats at 11 Hz, asleep at beat 41, under two water levels set through `SetWaterLevel` before the first step: 27 m submerged, and the P3.2e 21.5 m not submerged. A control run never receives a call, and the two runs are compared sample by sample — time, position, velocity, rotation bits and awake count — with the oracle throwing on any difference (`identical 1`), because the row closes on the call leaving the body bit-identical. The probes pin the no-op at runtime: the actor's runtime type resolves `FloatOnWater` to the `PhysicsActor` base virtual (`setter_base 1`, `setter_owner PhysicsActor` — no override in the Jolt chain), the setter has no getter (`setter_get none`), and `SceneObjectPart` holds no field or property named for the flag (`part_stores none`) — it is stored nowhere and persisted nowhere. The bare probe part's `PhysActor` is cleared when its run ends, because the part's finalizer would otherwise remove the actor through the `ParentGroup` a probe part does not have. `FloatOnWaterOracle.cs` is a recorder-only file; the no-native config project removes it, as it does the other harness recorders.

The same command writes `sit-ray.txt` (`SitRayOracle.cs`): the P3.25 untargeted sit ray — the pinned `JoltScene.SitAvatar` running `JoltSitAvatar.Sit` over twelve parts on the Pin9 harness, 11 Hz and 45 physics steps per second over 8 heartbeats with a `StepClock` at 250 ticks a reading: a slab, three boxes, three spheres, a box tilted 45° about X, a tall box, two welded physical pairs linked at beat 1, and a part the run removes before the calls. At beat 8 the pairs' settled poses are recorded on their bits, then eighteen Sit calls run through the real callback — the wide top's no-edge answer, the seat off a box's top edge, both side walks, the underside refusal, the camera inside the box, the three sphere-rule seats, the mid and tilted-box seats, the tall box's walk, the zero-direction click, the miss, the welded child's top, the welded root under its child, the welded sphere child's rule seat, the removed part and the null actor. Every call records the callback's answer (status, part id, offset and orientation as float bits), the rc and the call count the gate leaves, and the simulator budget's casts, refusals, cut shorts and charged ticks across it with the script budget's zero and the clock's own movement; the run throws unless the callback fired once with rc 1, nothing was refused or cut short and the script budget stayed at zero. `Util.FireAndForgetMethod` is set to `RegressionTest` for the calls, so the callback is synchronous and its exceptions rise, and restored after. `SitRayOracle.cs` is a recorder-only file; the no-native config project removes it, as it does the other harness recorders. The evidence is [docs/found/Q173.md](../../docs/found/Q173.md).

The same command writes `inertia.txt` (`InertiaOracle.cs`), the P3.86 no-op measurement: two dynamic one-metre boxes fall from the same height at the recording's rate, one given `SetInertiaData` with an override its body data does not match. The Jolt module overrides neither inertia virtual — `PhysicsActor.cs` 631–645's base get and empty set stand — so the recording requires the stored override to never reach the body: the created mass on both bodies at every beat, the free flight matching bit for bit through the envelope, one `AddAngularForce` torque on both at beat 1 applied as it comes (`JoltPrim.cs` 2199–2209) turning both by the same angular velocity from beat 2, and `GetInertiaData` on both answering the actor's base data — mass, centre of mass minus position, zero inertia, zero aux — at beats 0 and 9. `RequireInertiaFacts` refuses a run whose two bodies diverge in position, velocity or spin, whose spin never starts, or whose get answers the override.

The same command writes the seven speed-modifier channels and `avatar-guard.txt` (Q574, P3.87), from `AvatarOracle.cs`. Each channel is the harness scenario of that name — `avatar-walk` or `avatar-run` — run under `HarnessOptions.AvatarSpeedModifier`, the knob whose own comment names `ScenePresence.SpeedModifier (osSetSpeed)` (`Harness.cs` 87–88) and which the scenario multiplies into its request (`Harness.cs` 1180–1181 and 1203), exactly as `AddNewMovement` multiplies the normalised direction by its modifier (`ScenePresence.cs` 4022 at Pin10). The values are 2, 4, 0 and −1 on the walk channel and 2, 0 and −1 on the run; the modifier-1 point of each is the channel recorded before this row, which the harness ran at its own 1f default. Every recording this row adds writes the value it ran under as `speed_modifier`, eight hex digits of float bits, and the Rust replay reads it out of the fixture rather than assuming it; the run channel's modifier-4 point is left out and `AvatarOracle.cs`'s list says why — 20.52 m/s from x 170 for 5 s leaves the 256 m course, the pin holds the avatar at its region clamp (`JoltCharacter.KeepInRegion` 221–234, called from the actor's drain at 187) and measures 16.37 m/s over the clamped span, and this port keeps no actor object for that clamp, which D188 records in the registry. `avatar-guard.txt` is no scenario: the pinned backend driven directly, as `avatar-pushes.txt` is, writes a finite desired velocity and then each of four non-finite ones — a NaN in X, a NaN in Y, +∞ and −∞ — to `SetCharacterMovement` (3954–3966), reading the record's `DesiredVelocity`, `JumpRequested` and `Flying` and the character state back after every write. Each refusal asks for the jump and flying flags flipped, so a store that ran before the check answers the flipped flags instead of the stored ones. The pin asserts the same two rules itself, in `NonFiniteGuardTests.Mutator_drops_and_counts_non_finite` for this call and in `Actor_setters_call_the_guard_first` for `JoltCharacter.cs`'s `TargetVelocity`. The evidence is [docs/found/Q574.md](../../docs/found/Q574.md).

The same command writes `terrain-lift.txt` (`TerrainLiftOracle.cs`): P3.14a's terrain-edit lift, the character case P3.2e left — the pinned `JoltScene.SetTerrain` under a standing avatar at (170, 60) and a flying avatar two metres above the flat 25 m course at (180, 60): the field raises to 27 m at heartbeat 5 and lowers back to 25 m at heartbeat 12. Both avatars' backend state — position, reported and asked velocities, support, ground state and `Placed` — is read before and after each swap, and the standing one's samples ride both windows: the six settle beats on the raised surface and the sixteen fall beats from the lowering's own heartbeat (12) to rest, the swap step's fall included. The lift runs inside the call (`ReGroundAvatarsOnTerrainChange`, `JoltScene.cs` 3672–3689), so the post-swap reads already carry it: both avatars lift to their 28.05 m seats, and the lowering's after reads are the before reads to the byte — it pulls nobody down. `TerrainLiftOracle.cs` is a recorder-only file; the no-native config project removes it, as it does the other harness recorders. The same command writes `avatar-jump-air.txt` (`AvatarOracle.cs`): the unsupported jump attempt — an avatar, not flying, arriving 3 m above the seat and pressing `AvatarJump(0f)` once in the air at 0.5 s. Its state lines alone carry the module's `latched` bit (the actor's `_jumpLatched`, read after the heartbeat's input and before its step), so the press, the one-step latch and the drain's release on the unsupported state are all in the recording, and the fall, the landing and the no re-jump close the rest. The evidence is [docs/found/Q147.md](../../docs/found/Q147.md).

The same command writes six more channels (Q148, P3.14b), five harness
scenarios and one backend-direct probe, all from `AvatarOracle.cs`.
`avatar-platform.txt` and `avatar-platform-drop.txt` are the pin harness's
own platform scenarios — an avatar standing 10 s on the fixed 4×4×0.5 m
platform whose top is 3 m above the course, and an avatar arriving 3 m
above that seat (`PlatformDrop`, `Harness.cs` 788), falling and landing
on it: the standing and landing states on a support that is neither the
course nor the terrain. `avatar-stand-15.txt` and `avatar-stand-60.txt`
run the harness's `avatar-stand` scenario under the capture's new
`slopeDeg` override, which reaches `HarnessOptions.SlopeDeg` (`Harness.cs`
1842 reads `o.SlopeDeg ?? sc.Slopes[0]`): at 15°, inside the descriptor's
50° maximum, the avatar stands without creep; at 60°, over it, 56
`OnSteepGround` sliding states carry it 30.1 m down the face to rest at
the course toe. `avatar-stairs.txt` is the oracle's own staircase
(`NewStairsScenario`): three fixed boxes east of the walker on the flat
course — tops 0.3 m, 0.6 m and 1.2 m up, local ids 1003–1005 continuing
the harness's own — with the avatar stepping up the first two (0.3 m
risers, inside the 0.45 m `StepHeight`) and stopped by the wall (a 0.6 m
riser from tread B, over it). `avatar-loose-gate.txt` is no scenario: the
pinned backend driven directly, its private `LooseObjectInStep`
(`JoltPhysicsBackend.cs` 3255–3281) reflected and called against a
character settled on a static ground box — ten cases, each placing one
box, recording the verdict and the controller state the gate read, and
removing the box again, one term of the gate per case and one true
verdict between them. The evidence is [docs/found/Q148.md](../../docs/found/Q148.md).

The same command writes two more channels (Q195, P3.75) from `AvatarOracle.cs`'s shuttle capture: `shuttle-keyframed-0.txt` and `shuttle-keyframed-2.5-drop2.6.txt` run `ShuttleScenarios.Ride(false, ahead, drop:)` — a standing rider on a 9.9 × 9.9 × 0.3 m deck that `MovedByKeyframedMotion` drives 44 m out along +x at 3 m/s, slows over its last 7 m to 0.5 m/s, stops, waits 8 s and comes back (`ShuttleScenarios.cs` 8-21, 114-184) — at physics rate 0 and an 11 Hz heartbeat under `VehicleBehaviour InWorldz`, the deck the run's actor and the avatar its second actor. One channel stands the rider on the deck's middle; the other drops it 2.5 m ahead and 2.6 m above the seat. The capture attaches the avatar's own `AvatarCapture` to the run's second actor (`AttachOther`), reads the deck's body state (`TryGetBodyState`) per heartbeat beside the avatar's, and takes the pin's `ShuttleScenarios.Measure` figures (296-340) after the run — where the avatar is against the deck and how it moves once the deck has stopped. Each channel carries the avatar's state lines, the deck body's line per heartbeat (its handle, which steps a generation as the hint recreates the body on the way on and at `EndHint`, with its pose, velocity and awake bit), the object sample per heartbeat (the deck object's place, the avatar object's place and velocity, and the engine's awake rigid-body count), the scenario's own constants as the bits the run used, and the eight figures. The deck's object velocity and `IsColliding` are not written: a non-physical prim reports no velocity, and the contact bookkeeping is P3.14c's. The evidence is [docs/found/Q195.md](../../docs/found/Q195.md).

The same command writes `shape-type.txt` (`ShapeTypeOracle.cs`): P3.51's shape-type rules through the linkset section, in one real group on the rate-0 harness at 11 Hz — a physical 2 × 3 × 4 m cut-box root (`ProfileBegin` 9375, density 1000) of shape type CONVEX and an uncut 1 m box child of density 500 three metres east, both buoyancy 1, so `ScriptGravityFactor` is zero (`JoltPrim.cs` 1812–1819) and neither part moves. It walks the row's closes: a lone root's `NONE` restores the default — prim for a non-mesh part — and re-cooks the shape on the same body (`Rebuild`, `JoltPrim.cs` 962–985), the kind going from `hull(mesher)` to the two-cell cells kind with the mesher's closed-mesh volume; the link welds at the next drain, the compound's `BodyMass` the `LinksetMass` sum asserted bit for bit against the two parts' own `Mass` readouts, and camera rays naming each part by its own local id; the child's `NONE` is kept — a child keeps its value — and its actor removed (`RemovePrim`, `JoltScene.cs` 1134–1142, whose `Destroy` detaches the welded child), the `none` line carrying the world pose and rotation the scene reads before the actor leaves, the `gone` line carrying the local id out of the scene's `_prims` at once, and the root's weld rebuilding without it; a ray down the child's place then misses. The switch back re-creates the actor through the nine-argument `AddPrimShape` on a new body handle, asserted against the first child's, and the re-weld restores the group's exact mass bits. Beats 8–11 repeat the root's delivery while the root is a compound root, through `RecookLinkedShape` (`JoltPrim.cs` 497–511), whose drain replaces the root's body — asserted by the handle change. The CONVEX re-cook fills the wedge the cells leave open (the convex recording's hull volume bits are this same cut box's), so its `BodyMass` is the hull root's sum, above the cells'; the `NONE` restore returns the group to beat 7's mass and count bits. `ShapeTypeOracle.cs` is a recorder-only file; the no-native config project removes it, as it does the other harness recorders.

The same command writes `avatar-marker.txt` (`AvatarOracle.cs`): P3.13a2's marker after the bind — the pinned backend driven directly, as `avatar-pushes.txt` and `avatar-mass.txt` are, no scenario, no terrain, no stepping — in the two table states the row names. On the default table the bind leaves a kinematic marker on the AvatarQuery layer (`JoltPhysicsBackend.cs` 3084–3123) whose record fields, body state (`TryGetBodyState`, 2996–3018) and `QueryFilter.Avatar` cast all carry the descriptor's user data (4244 — the backend-probe series continues), the cast returning the pin's own hit geometry to the bit and the plain filter returning nothing (the arm at 4931–4934). On a table raw-filled to 16 through the backend's `CreateBody` — the terrain-refusal case's fill, because the scene's box admission reserves the terrain slot and can never fill the table — the bind still creates the character, refuses only the marker, counts one `BodyCreateFailures` (3099–3105, whose documentation names "avatar query markers", `IPhysicsBackend.cs` 534–539) and leaves `MarkerBodyId` 0 with no marker record, and the avatar filter finds no avatar. Two reads must match; the pinned checkout is not modified. The evidence is [docs/found/Q109b.md](../../docs/found/Q109b.md).

The same command writes `avatar-size.txt` (`AvatarOracle.cs`): P3.14e's avatar size — the pinned backend and the pinned actor driven directly, as `avatar-marker.txt` and `avatar-mass.txt` are, no scenario, no terrain, no stepping. Each case builds a real `JoltCharacter` by reflection over a real `JoltPhysicsBackend` on a `new JoltScene()` with the region size set, casts one axial and one or two offset rays with `QueryFilter.Avatar` from 2 m above the centre, sets the actor's `Size` through the public property — which is what `ScenePresence.cs` 2227's `setAvatarSize` reaches — and reads the record, the actor, the controller's mass and id and the rays again. The five cases are a shrink and a grow, each carrying an off-axis ray only one of the two radii covers so the old shape is shown gone and the new one present; a height-only change, which leaves the supporting radius and so the controller alone while the record's mass moves; a 0.05 m footprint against `CapsuleFromSize`'s 0.2 m floor, with a 0.3 m ray missing and a 0.15 m ray still hitting; and the no-op control, the size the actor already holds. The controller and the two shapes are compared by reference, so `after_controller_replaced` and `after_shapes_replaced` are the pin's own identity verdicts and not a reading of the radius. Two reads must match; the pinned checkout is not modified. The evidence is [docs/found/Q151.md](../../docs/found/Q151.md).

The same command also writes `boat.txt` (`BoatOracle.cs`), the C# side of Q161's vehicle envelope: the harness's own `boat` scenario (`Harness.cs` 973–989) — `VEHICLE_TYPE_BOAT` with the shipped `[Jolt]` section's presets (`VehicleBehaviour = InWorldz`, the Legacy preset set), on 10 m of water, a flat terrain level under a water plane at 20 m, a 3 × 1.5 × 0.5 m box at density 1000 with the simulator-default material, motor `<5, 0, 0>` held for 5 s then released, 30 s, stop at rest — at physics rate 0, one backend step per 1/11 s heartbeat with the shipped `CollisionSteps` 6, on the deterministic linux-x64 joltc the pin records, with the harness's injected `VehicleClock`. The recording carries the run's inputs, the box as `Setup` placed it, the motor schedule `HoldMotor` derives from those constants, one sample line per heartbeat and the pin's own `Summary` figures. The four mode words and the box are read off the run itself, not transcribed: `BoatWatch.Read` takes them from the scene `Harness.Run` built and the actor its `Setup` placed while both are still live, and `BoatWatch.Confirm` refuses to record when any of them is not the stock mode the row requires or not a word the shipped section sets for itself; `BoatText` captures twice and compares ordinal before writing, so a run that is not stable cannot be recorded, and a pin whose stock mode moved fails the capture instead of writing a word nothing ran under. `BoatOracle.cs` is a recorder-only file; the no-native config project removes it, as it does the other harness recorders. The evidence is [docs/found/Q161.md](../../docs/found/Q161.md).

The same command also writes `attract-roll.txt` and `attract-pitch.txt` (`AttractOracle.cs`), the C# side of Q164's vertical-attractor envelope: the harness's own `attract-roll` and `attract-pitch` scenarios (`Harness.cs` 1031-1046) — `VEHICLE_TYPE_BALLOON` with the shipped `[Jolt]` section's presets (`VehicleBehaviour = InWorldz`, the Legacy preset set), the `(1,1,1)` box at `(128, 128, 40)` on the flat terrain level under the water plane at 20 m, the scenario's three overrides (`HOVER_TIMESCALE` 1000, which the section's 300 clamps; `ANGULAR_FRICTION_TIMESCALE` (1000, 1000, 1000); `BANKING_EFFICIENCY` 0) and the 30-degree tilt at 2 s — at physics rate 0, one backend step per 1/11 s heartbeat with the shipped `CollisionSteps` 6, on the deterministic linux-x64 joltc the pin records, with the harness's injected `VehicleClock`. The recording carries the tilt's quaternion, heartbeat and time, the run's effective parameter set as the pin's own controller getters answer it, the engine flag word, one sample line per heartbeat and the pin's own `Summary` and tilt figures. As with the boat, the mode words and the box are read off the run itself, not transcribed: `AttractWatch.Read` takes them from the scene `Harness.Run` built and the actor its `Setup` placed while both are still live, `AttractWatch.NoteTilt` catches the tilt write's own quaternion before and after it, and `AttractWatch.Confirm` refuses to record when any of them is not the stock mode the row requires or not a word the shipped section sets for itself; `AttractRollText`/`AttractPitchText` capture twice and compare ordinal before writing, so a run that is not stable cannot be recorded, and a pin whose stock mode moved fails the capture instead of writing a word nothing ran under. `AttractOracle.cs` is a recorder-only file; the no-native config project removes it, as it does the other harness recorders. The evidence is [docs/found/Q164.md](../../docs/found/Q164.md).

The same command writes `avatar-position.txt` (`AvatarOracle.cs`): Q150's
P3.14d position set — the pinned backend and the pinned actor driven directly,
as `avatar-marker.txt` and `avatar-size.txt` are, no scenario and no terrain,
fourteen cases each on its own backend and each stepped through the record's
own `StepCharacter` at 1/11 s so a carry and a clear are observable through
motion. Nine backend cases close `SetCharacterTransform`
(`JoltPhysicsBackend.cs` 3795–3807: the `IsFinite`/`IsUsable` guard 2033–2041
before the table, the position, the rotation and `Placed` under the gate, the
velocity carried, a refusal counted once 2044–2045) and `ReGroundCharacter`
(3819–3839) — the fall and carry, the clear, the stand-up set-out inside the
harness scenario's own cube with `AvatarStandUpSetOutTests.cs`'s bounds, a
quarter turn that an identity-only case could not tell from a dropped write,
and the five refusals. Five drive a real `JoltCharacter` built by reflection
over a real backend, as `avatar-size.txt` does, and close the actor's
`Position` setter (`JoltCharacter.cs` 281–293), the guardless `ReGround`
(298–307) and the carry-back `PlaceBackOnGround` (311–319); that pair of
guards is the point of the two NaN cases. Every descriptor lane of those five
is read off the pin — the capsule, the mass, the slope, the step height, the
push strength, the jump speed and the contact flag off the character record,
the size, the centre and the user data the probe's own arguments, and the
facing off the actor's `_orientation` field, which `CreateCharacterInternal`
assigns to `desc.Orientation` at 159 from the initialiser at 47 and whose only
writer is the `Orientation` setter at 328–336 — so the recording is the pin's
value lane by lane and `record-verify` goes red on a move of any of them. The
facing lane was a hand-written identity literal until Q150's review round, the
one shape of lane a recording can carry and still never fail while its only
consumer is a pass-through comparison. Two reads must match; the pinned
checkout is not modified. The evidence is
[docs/found/Q150.md](../../docs/found/Q150.md).

The same command writes `cast-ray-terrain.txt` (`CastRayTerrainOracle.cs`): Q471's cast-ray recording scene and ray — the flat 20 m heightmap and the vertical ray `<128,128,52>` to `<128,128,20>` the recording's default case rides — answered by the pin's own five-argument `RaycastWorld` (`JoltScene.cs` 2283-2284) with the filter the body's default-options walk builds (`LSLSystemAPI.cs` 17631-17651) and the asked count `min(256, 1 + ownPrims)` = 2. No C# arithmetic produces Jolt's heightfield answer, so the recording exists for it: the terrain hit's position z, the normal's odd y and the depth — the three bit groups the script-oracle stand-in (`tools/script-oracle/Sets/CastRay.cs`) scripts — are captured from the pin's module and the deterministic linux-x64 joltc the pin records. `crates/ferroan-physics/tests/cast_terrain_bits.rs` rebuilds the scene, requires Ferroan's native link to answer the recorded bits exactly, and ties the capture to the stand-in's constants. The harness takes the course's water level; water has no body (`ToQueryFilter`'s comment, `JoltScene.cs` 2483-2484) and no dynamic body is in the scene, so the fixture does not record it, as `sit-ray.txt` and `ray-budgets.txt` do not. `CastRayTerrainOracle.cs` is a recorder-only file; the no-native config project removes it, as it does the other harness recorders. The evidence is [docs/found/Q471.md](../../docs/found/Q471.md).

Build output goes under `.scratch/jolt-record-oracle/`. The project sets
`UseSharedCompilation` to false. The live workflow runs `record-verify`.
