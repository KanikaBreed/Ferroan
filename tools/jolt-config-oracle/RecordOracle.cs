// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// In-process Harness.Run for the pinned `drop` scenario, on the deterministic linux-x64 joltc
// the pin records (origin Rebuilt, joltc 886e0886, Jolt e77f1755).
// Samples keep the harness floats. ToCsv is not the trace.
// The same run writes analytic-envelope.txt: mass, one ray, and the dynamic
// free-flight position and velocity after each of the first two heartbeats.
// It also writes falling.txt: three boxes under the gravity law, before contact.
// It also writes terrain-swap.txt: the rest-ground box asleep on the flat field when
// SetTerrain swaps it under the box and SetWaterLevel takes the water as its own
// input, with the handles, the rays and the counters around the released old handle.
// It also writes terrain-refusal.txt: SetTerrain when the body table is full,
// and the same call when the table still has room.
// It also writes body-flags.txt: create-time layer, the inert wake, a selected
// body held still, a phantom falling through a static box, and a volume-detect
// overlap scored without a collision subscription. A second dynamic box, one
// metre from the first and still inside the detector, makes that score 2.
// It also writes scene-settings.txt: [Jolt] Gravity 0 and -3.5 on one
// 45 Hz drop, and a MaxBodies 2 table that holds the terrain and one box.
// It also writes targets.txt: one physical box, stepped through a move, a
// cancel, hover and repel at two heights, a grab, a grab that starts with
// spin, a hover-only Second Life interval, and a move held until the box rests.
// It also writes angular-target.txt: one air box under the rotation look-at,
// the Second Life 90 degree spring, a cancel, a sub-minimum strength that acts
// nothing, the kept request started, the InWorldz Halcyon law, the same law at
// a strength and damping outside ClampRotLookAt's bounds, the spring's timescale
// at a clamped damping above the strength and at an unclamped strength, and a
// script spin switched off with the target in the same boundary
// (AngularTargetOracle.cs).
// It also writes toggle.txt: a live physical recreate, a phantom pass, and
// volume detect winning over phantom.
// It also writes resize.txt: an uncut resize, a sphere reshape, and the size hold.
// It also writes pose.txt: one position set and one rotation set that make a
// static support kinematic, and the step that then moves that body.
// It also writes grab.txt (GrabOracle.cs): two airborne drags through core's
// own grab handler — a side drag and a lift, each released as the cursor stops
// and watched coasting — with the command core gave before each step and the
// state after it.
// It also writes keyframed.txt: repeated position sets moved over the covered
// time of a substepping heartbeat, a heartbeat that takes no step, a jump, a
// follow-band hold and a turn past the jump angle (KeyframedOracle.cs).
// It also writes hull-cells.txt: the hull and mesh cook volume bits of the
// box, cut box and hollow box cells the cells fixture names, one unit-cube
// mesh, and a two-hull linkset compound, and for each cell case the real
// Build acceptance over the same rings (HullCellsOracle.cs).
// It also writes scene-contacts.txt: the backend contact reports PushContact
// builds for a watched drop, a quiet drop and a tilted spin onto one static
// platform, driven on the backend itself (ContactsOracle.cs).
// It also writes linkset.txt: a two-part linkset through the deferred weld,
// its unequal densities and turned child, the mass-weighted centre, the
// spinning-child delink and the shape counts (LinksetOracle.cs).
// It also writes linkset-cyl.txt: the same walk over two uncut cylinders, the
// one analytic shape the pin cooks with a non-identity axis correction, so the
// rotation and centre of mass a part's correction turns are compared
// (LinksetCylOracle.cs).
// It also writes prim-cells.txt: the hole two physical default-type prims
// keep, the rays down them on the Static|Dynamic filter, the convex
// contrast that fills the hole, and each actor's mass bits
// (PrimCellsOracle.cs).
// It also writes linkset-cells.txt: a two-metre cut child welded into a box
// root, the shape density the weld writes per hull through MakeShapePrivate —
// which first re-cooks the child's cells at its own size, because the scaled
// record it was placed with takes no density — the mass sum the welded
// linkset carries, and rays whose answers name the struck child while the cut
// hole stays open inside the compound (LinksetCellsOracle.cs).
// It also writes toggle-cells.txt: the physical toggle that re-cooks a cut
// prim, static then dynamic then static for three hollow boxes, with the
// collision topology, the preserved pose and the layer precedence of each
// phase (ToggleCellsOracle.cs).
// It also writes cut-ray.txt: the P3.7a cut box mesher-cooked and cast through
// JoltScene.RaycastWorld, a hit through the cut and a miss through the opening
// (CutRayOracle.cs).
// It also writes convex.txt: one explicit convex hull of a physical cut-box
// part of shape type CONVEX, its non-zero mass and its rest through sleep
// (ConvexOracle.cs).
// It also writes materials.txt: the four live setters on one rate-0 scene,
// the preset tables and the guards' refusals, and the sleep-and-wake cases
// (MaterialsOracle.cs).
// It also writes complexity.txt: [Jolt] MaxPhysicalComplexity on both
// layers — the counts, the linkset totals, every trigger's heard detail and
// the silent controls on a scene driven straight from the module, and on
// real Scenes the owner's alert, the non-physical result, the told mark and
// the cost sums (ComplexityOracle.cs).
// It also writes float-on-water.txt: the real compiled
// SceneObjectPart.SetFloatOnWater against the harness's own actor, a control
// run and a called run that must be bit-identical, submerged and not
// submerged at their own SetWaterLevel, and the probes that pin the no-op
// setter (FloatOnWaterOracle.cs).
// It also writes avatar-stand.txt, avatar-walk.txt and
// avatar-stand-up-inside.txt (Q394): the harness scenarios of those names at
// physics rate 0, the character's per-heartbeat state, the query marker's
// synced pose and the terrain the avatar stands on. The stand-up-inside
// avatar arrives mid-run and its recording carries the heartbeats before it.
// It also writes avatar-pushes.txt (Q394): not a scenario — the pinned
// backend driven directly, recording what `ApplyPushes` (4031-4062) returns
// and writes for vectors chosen so the quadratic's root, the cap, the flying
// branch, the slow-only clamp and the allowance refill are each observable,
// under three caps (5, 0 and NaN).
// It also writes inertia.txt: a stored PhysicsActor inertia override beside a
// control body, with the mass, free flight, one rotational impulse and the
// actor's base GetInertiaData that must not change with it (InertiaOracle.cs).
// It also writes shape-type.txt: PRIM_PHYSICS_SHAPE_TYPE through the scene
// setter in a real linkset - a NONE root re-cooked on its own body, a NONE
// child whose actor leaves and comes back re-welded to the group's mass,
// and the same root deliveries on a welded root (ShapeTypeOracle.cs).
// It also writes push-box.txt: the harness push-box scenario on the backend
// itself - an impulse push, the same push as a force, a rotation-locked box
// and a watched step-listener attach, wake and detach (ForcesOracle.cs).
// It also writes push-scale.txt (Q126): the prim-level force paths at Pin9 -
// four settled wood boxes take one push each at t = 5 s on the rate-0 and
// the rate-45 harness scenes (the scaled linear push, the ordinary linear
// force, the angular push and the ordinary angular impulse), and a free-fall
// box takes an ordinary angular request past LimitTorque's cut (
// PushScaleOracle.cs).
// It also writes angular-lock.txt (Q125): the six axis-lock and unlock controls
// at Pin9 - ten wood boxes in free flight under setup locks take impulses,
// unlocks and a stop-the-spin lock, and three cylinders take the same impulse
// with their locks mapped through the axis correction (AngularLockOracle.cs).
// It also writes boat.txt (Q161, P3.20b): the harness boat scenario at physics
// rate 0 with the shipped [Jolt] section - the vehicle envelope's C# side, the
// integrated channel and the pin's own summary figures (BoatOracle.cs).
// It also writes script-force.txt: the pin's script-force path on a real
// JoltScene - the region-axes vectors through the engine's capped
// ApplyForce/ApplyTorque, the prim-axes vectors through the
// ScriptForceStepProvider's per-slice impulses, the clear that detaches it,
// the two recreations that drop and re-arm it, and the absurd vectors both
// paths cut to the speed-cap impulses, each beat carrying the live backend
// state, the provider count, the collision-slice count, the armed flag, the
// body handle and the awake flag (ScriptForceOracle.cs).
// It also writes carturn.txt (Q162, P3.20c): the harness carturn scenario at
// physics rate 0 with the shipped [Jolt] section - the stock InWorldz car with
// its motor and angular motor held for the hold and released, the angular
// motor's integrated ramp and decay, and the pin's own summary figures
// (CarTurnOracle.cs).
// It also writes attract-roll.txt and attract-pitch.txt (Q164, P3.21b): the
// harness attract scenarios at physics rate 0 with the shipped [Jolt] section
// - the stock InWorldz balloon rolled, then pitched, 30 degrees at the
// release, the vertical attractor's integrated return over the scenario's own
// 30 s, the run's effective vehicle parameters as the exact corrective
// commands, and the pin's own summary figures (AttractOracle.cs).
// It also writes cast-ray-terrain.txt: the cast-ray recording's scene and ray -
// the flat 20 m map and the vertical ray the recording's default case casts -
// answered by the pin's own five-argument RaycastWorld, the three terrain-hit
// bit groups the script-oracle stand-in scripts taken from the pin's capture
// (CastRayTerrainOracle.cs).
// The pinned checkout is not modified.

using System.Globalization;
using System.Reflection;
using System.Security.Cryptography;
using System.Text;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Region.PhysicsModules.Jolt;
using OpenSim.Region.PhysicsModules.Jolt.Backend;
using OpenSim.Region.PhysicsModules.Jolt.Harness;
using OpenSim.Region.PhysicsModules.SharedBase;

namespace Ferroan.JoltConfigOracle;

sealed class NativeSkip : Exception
{
    internal NativeSkip(string message) : base(message) { }
}

static partial class RecordOracle
{
    const string FormatLine = "format 1";
    const string ScenarioName = "drop";
    const long AnchorBytes = 2701768;
    const string AnchorSha = "27EFC48C813E75294DA11EAF22618BC1E0A5426A50EDDE7870EF4A60C8E4288B";
    const string AnchorFile = "libjoltc.so";
    const string AnchorRid = "linux-x64";
    const JoltNativeOrigin AnchorOrigin = JoltNativeOrigin.Rebuilt;
    // The harness baseline folder for the anchor (BaselineCheck.KeyFor of its record).
    const string Baseline = "det-886e0886-linux-x64";
    const int SubscribeMs = 100;

    const BindingFlags Inst = BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic;
    const BindingFlags Stat = BindingFlags.Static | BindingFlags.Public | BindingFlags.NonPublic;

    internal static void Generate(string directory, string revision, string reference)
    {
        string scratch = directory + ".partial";
        if (Directory.Exists(scratch))
            Directory.Delete(scratch, true);
        Directory.CreateDirectory(scratch);
        try
        {
            WriteTree(scratch, revision, reference);
            if (Directory.Exists(directory))
                Directory.Delete(directory, true);
            Directory.Move(scratch, directory);
        }
        catch
        {
            if (Directory.Exists(scratch))
                Directory.Delete(scratch, true);
            throw;
        }
        Console.WriteLine("generate: " + ScenarioName + " recording on " + Baseline);
    }

    internal static void Verify(string directory, string revision, string reference)
    {
        string scratch = directory + ".verify";
        if (Directory.Exists(scratch))
            Directory.Delete(scratch, true);
        Directory.CreateDirectory(scratch);
        try
        {
            WriteTree(scratch, revision, reference);
            CompareTrees(scratch, directory);
            RequireRejected(scratch, directory, ScenarioName + "/clock.txt", ScenarioName + "/negative-clock.txt");
            RequireRejected(scratch, directory, ScenarioName + "/events.txt", ScenarioName + "/negative-collider.txt");
        }
        finally
        {
            if (Directory.Exists(scratch))
                Directory.Delete(scratch, true);
        }
        Console.WriteLine("verify: " + ScenarioName + " matches Harness.Run");
    }

    static void RequireRejected(string scratch, string directory, string channel, string negative)
    {
        string channelPath = Path.Combine(scratch, channel);
        string original = File.ReadAllText(channelPath);
        File.WriteAllText(channelPath, File.ReadAllText(Path.Combine(scratch, negative)));
        try
        {
            try
            {
                CompareTrees(scratch, directory);
            }
            catch (InvalidOperationException rejected)
            {
                if (rejected.Message.Contains(channel, StringComparison.Ordinal))
                    return;
                throw;
            }
            throw new InvalidOperationException(negative + " was accepted as " + channel);
        }
        finally
        {
            File.WriteAllText(channelPath, original);
        }
    }

    static void WriteTree(string directory, string revision, string reference)
    {
        Captured captured = Capture(revision);
        Dictionary<string, string> first = Encode(captured);
        Dictionary<string, string> second = Encode(captured);
        if (first.Count != second.Count)
            throw new InvalidOperationException("recording encode was not stable");
        foreach (KeyValuePair<string, string> pair in first)
        {
            if (!second.TryGetValue(pair.Key, out string again) || again != pair.Value)
                throw new InvalidOperationException(pair.Key + " differed between two encodes");
            RejectMachinePaths(pair.Value, reference);
        }
        var manifest = new StringBuilder();
        manifest.Append(FormatLine).Append('\n');
        manifest.Append("revision ").Append(revision).Append('\n');
        manifest.Append("baseline ").Append(Baseline).Append('\n');
        manifest.Append("scenario ").Append(ScenarioName).Append('\n');
        manifest.Append('\n');
        manifest.Append(ScenarioName).Append('\n');
        manifest.Append("analytic-envelope").Append('\n');
        manifest.Append("falling").Append('\n');
        manifest.Append("terrain-refusal").Append('\n');
        manifest.Append("mesh").Append('\n');
        manifest.Append("rest\nslope\n");
        manifest.Append("terrain-swap").Append('\n');
        manifest.Append("body-flags").Append('\n');
        manifest.Append("scene-rays").Append('\n');
        manifest.Append("scene-settings").Append('\n');
        manifest.Append("targets").Append('\n');
        manifest.Append("angular-target").Append('\n');
        manifest.Append("hover-ground").Append('\n');
        manifest.Append("hover-ground-east").Append('\n');
        manifest.Append("toggle").Append('\n');
        manifest.Append("resize").Append('\n');
        manifest.Append("pose").Append('\n');
        manifest.Append("grab").Append('\n');
        manifest.Append("keyframed").Append('\n');
        manifest.Append("camera-cast").Append('\n');
        manifest.Append("camera-shapes").Append('\n');
        manifest.Append("camera-fall").Append('\n');
        manifest.Append("camera-linkset").Append('\n');
        manifest.Append("camera-bounce").Append('\n');
        manifest.Append("camera-tip").Append('\n');
        manifest.Append("camera-unlink").Append('\n');
        manifest.Append("hull-cells").Append('\n');
        manifest.Append("scene-contacts").Append('\n');
        manifest.Append("linkset").Append('\n');
        manifest.Append("linkset-cyl").Append('\n');
        manifest.Append("prim-cells").Append('\n');
        manifest.Append("linkset-cells").Append('\n');
        manifest.Append("toggle-cells").Append('\n');
        manifest.Append("cut-ray").Append('\n');
        manifest.Append("convex").Append('\n');
        manifest.Append("materials").Append('\n');
        manifest.Append("resize-cells").Append('\n');
        manifest.Append("landing-ray").Append('\n');
        manifest.Append("rez-ray").Append('\n');
        manifest.Append("hull-fallback").Append('\n');
        manifest.Append("complexity").Append('\n');
        manifest.Append("float-on-water").Append('\n');
        manifest.Append("ray-budgets").Append('\n');
        manifest.Append("avatar-stand").Append('\n');
        manifest.Append("avatar-walk").Append('\n');
        manifest.Append("avatar-stand-up-inside").Append('\n');
        manifest.Append("avatar-pushes").Append('\n');
        manifest.Append("avatar-run").Append('\n');
        manifest.Append("avatar-buoyancy-1").Append('\n');
        manifest.Append("avatar-buoyancy-half").Append('\n');
        manifest.Append("avatar-fly-buoyancy").Append('\n');
        manifest.Append("avatar-fly-buoyancy-0").Append('\n');
        // Q574 (P3.87): the seven speed-modifier channels and the guard probe.
        foreach ((string file, _, _) in SpeedModifierChannels)
            manifest.Append(file).Append('\n');
        manifest.Append("avatar-guard").Append('\n');
        manifest.Append("avatar-jump").Append('\n');
        manifest.Append("avatar-jump-air").Append('\n');
        manifest.Append("terrain-lift").Append('\n');
        manifest.Append("avatar-fly-up").Append('\n');
        manifest.Append("avatar-fly-down").Append('\n');
        manifest.Append("avatar-fly-to-walk").Append('\n');
        manifest.Append("avatar-mass").Append('\n');
        // Q148 (P3.14b): the platform stand and drop, the stand at the walkable
        // and steep slopes, the staircase and the loose-object gate probe.
        manifest.Append("avatar-platform").Append('\n');
        manifest.Append("avatar-platform-drop").Append('\n');
        manifest.Append("avatar-stand-15").Append('\n');
        manifest.Append("avatar-stand-60").Append('\n');
        manifest.Append("avatar-stairs").Append('\n');
        manifest.Append("avatar-loose-gate").Append('\n');
        // Q195 (P3.75): the two shuttle channels — the rider on the keyframed
        // deck, standing and dropped.
        manifest.Append("shuttle-keyframed-0").Append('\n');
        manifest.Append("shuttle-keyframed-2.5-drop2.6").Append('\n');
        manifest.Append("sit-ray").Append('\n');
        manifest.Append("inertia").Append('\n');
        manifest.Append("fast-body").Append('\n');
        manifest.Append("shape-type").Append('\n');
        manifest.Append("push-box").Append('\n');
        manifest.Append("push-scale").Append('\n');
        manifest.Append("angular-lock").Append('\n');
        // Q109b (P3.13a2): the marker after the bind — the open table's query
        // marker and the full table's refusal, the backend driven directly.
        manifest.Append("avatar-marker").Append('\n');
        // Q151 (P3.14e): the avatar size — the pin's own Size setter against a
        // live backend, the new descriptor, the new mass and the query at the
        // new radius with the old shape gone.
        manifest.Append("avatar-size").Append('\n');
        // Q150 (P3.14d): the avatar position set — the pin's
        // SetCharacterTransform and ReGroundCharacter against a live backend,
        // the velocity carry and clear through steps, the stand-up set-out
        // inside the harness's own cube, the rotation lane, the five refusals
        // and the actor's three position laws.
        manifest.Append("avatar-position").Append('\n');
        manifest.Append("boat").Append('\n');
        manifest.Append("script-force").Append('\n');
        // Q162 (P3.20c): the carturn recording — the angular motor and banking's
        // integrated channel, shared with P3.22a (Q165).
        manifest.Append("carturn").Append('\n');
        // Q164 (P3.21b): the attract recordings — the roll, then the pitch,
        // perturbation of a buoyant balloon under the stock InWorldz vertical
        // attractor, and its integrated return.
        manifest.Append("attract-roll").Append('\n');
        manifest.Append("attract-pitch").Append('\n');
        manifest.Append("cast-ray-terrain").Append('\n');
        File.WriteAllText(Path.Combine(directory, "manifest.txt"), manifest.ToString());
        string caseDir = Path.Combine(directory, ScenarioName);
        Directory.CreateDirectory(caseDir);
        foreach (KeyValuePair<string, string> pair in first)
            File.WriteAllText(Path.Combine(caseDir, pair.Key), pair.Value);
        string envelope = EnvelopeText();
        RejectMachinePaths(envelope, reference);
        File.WriteAllText(Path.Combine(directory, "analytic-envelope.txt"), envelope);
        File.WriteAllText(Path.Combine(directory, "scene-rays.txt"), SceneRaysText());
        File.WriteAllText(Path.Combine(directory, "rest.txt"), RestText());
        File.WriteAllText(Path.Combine(directory, "slope.txt"), SlopeText());
        string terrainSwap = TerrainSwapText();
        RejectMachinePaths(terrainSwap, reference);
        File.WriteAllText(Path.Combine(directory, "terrain-swap.txt"), terrainSwap);
        string falling = FallingText();
        RejectMachinePaths(falling, reference);
        File.WriteAllText(Path.Combine(directory, "falling.txt"), falling);
        string refusal = TerrainRefusalText();
        RejectMachinePaths(refusal, reference);
        File.WriteAllText(Path.Combine(directory, "terrain-refusal.txt"), refusal);
        string mesh = MeshCacheText();
        RejectMachinePaths(mesh, reference);
        File.WriteAllText(Path.Combine(directory, "mesh.txt"), mesh);
        string flags = BodyFlagsText();
        RejectMachinePaths(flags, reference);
        File.WriteAllText(Path.Combine(directory, "body-flags.txt"), flags);
        string settings = SettingsText();
        RejectMachinePaths(settings, reference);
        File.WriteAllText(Path.Combine(directory, "scene-settings.txt"), settings);
        string targets = TargetTrajectoryText();
        RejectMachinePaths(targets, reference);
        File.WriteAllText(Path.Combine(directory, "targets.txt"), targets);
        string angularTarget = AngularTargetText();
        RejectMachinePaths(angularTarget, reference);
        File.WriteAllText(Path.Combine(directory, "angular-target.txt"), angularTarget);
        string hoverGround = HoverGroundText(false);
        RejectMachinePaths(hoverGround, reference);
        File.WriteAllText(Path.Combine(directory, "hover-ground.txt"), hoverGround);
        string hoverEast = HoverGroundText(true);
        RejectMachinePaths(hoverEast, reference);
        File.WriteAllText(Path.Combine(directory, "hover-ground-east.txt"), hoverEast);
        string toggle = ToggleText();
        RejectMachinePaths(toggle, reference);
        File.WriteAllText(Path.Combine(directory, "toggle.txt"), toggle);
        string resize = ResizeText();
        RejectMachinePaths(resize, reference);
        File.WriteAllText(Path.Combine(directory, "resize.txt"), resize);
        string pose = PoseText();
        RejectMachinePaths(pose, reference);
        File.WriteAllText(Path.Combine(directory, "pose.txt"), pose);
        string grab = GrabText();
        RejectMachinePaths(grab, reference);
        File.WriteAllText(Path.Combine(directory, "grab.txt"), grab);
        string keyframed = KeyframedText();
        RejectMachinePaths(keyframed, reference);
        File.WriteAllText(Path.Combine(directory, "keyframed.txt"), keyframed);
        string cameraCast = CameraCastText();
        RejectMachinePaths(cameraCast, reference);
        File.WriteAllText(Path.Combine(directory, "camera-cast.txt"), cameraCast);
        string cameraShapes = CameraShapesText();
        RejectMachinePaths(cameraShapes, reference);
        File.WriteAllText(Path.Combine(directory, "camera-shapes.txt"), cameraShapes);
        string cameraFall = CameraFallText();
        RejectMachinePaths(cameraFall, reference);
        File.WriteAllText(Path.Combine(directory, "camera-fall.txt"), cameraFall);
        string cameraLinkset = CameraLinksetText();
        RejectMachinePaths(cameraLinkset, reference);
        File.WriteAllText(Path.Combine(directory, "camera-linkset.txt"), cameraLinkset);
        string cameraBounce = CameraBounceText();
        RejectMachinePaths(cameraBounce, reference);
        File.WriteAllText(Path.Combine(directory, "camera-bounce.txt"), cameraBounce);
        string cameraTip = CameraTipText();
        RejectMachinePaths(cameraTip, reference);
        File.WriteAllText(Path.Combine(directory, "camera-tip.txt"), cameraTip);
        string cameraUnlink = CameraUnlinkText();
        RejectMachinePaths(cameraUnlink, reference);
        File.WriteAllText(Path.Combine(directory, "camera-unlink.txt"), cameraUnlink);
        string hullCells = HullCellsText();
        RejectMachinePaths(hullCells, reference);
        File.WriteAllText(Path.Combine(directory, "hull-cells.txt"), hullCells);
        string sceneContacts = SceneContactsText();
        RejectMachinePaths(sceneContacts, reference);
        File.WriteAllText(Path.Combine(directory, "scene-contacts.txt"), sceneContacts);
        string linkset = LinksetText();
        RejectMachinePaths(linkset, reference);
        File.WriteAllText(Path.Combine(directory, "linkset.txt"), linkset);
        string linksetCyl = LinksetCylText();
        RejectMachinePaths(linksetCyl, reference);
        File.WriteAllText(Path.Combine(directory, "linkset-cyl.txt"), linksetCyl);
        string primCells = PrimCellsText();
        RejectMachinePaths(primCells, reference);
        File.WriteAllText(Path.Combine(directory, "prim-cells.txt"), primCells);
        string linksetCells = LinksetCellsText();
        RejectMachinePaths(linksetCells, reference);
        File.WriteAllText(Path.Combine(directory, "linkset-cells.txt"), linksetCells);
        string toggleCells = ToggleCellsText();
        RejectMachinePaths(toggleCells, reference);
        File.WriteAllText(Path.Combine(directory, "toggle-cells.txt"), toggleCells);
        string cutRay = CutRayText();
        RejectMachinePaths(cutRay, reference);
        File.WriteAllText(Path.Combine(directory, "cut-ray.txt"), cutRay);
        string convex = ConvexText();
        RejectMachinePaths(convex, reference);
        File.WriteAllText(Path.Combine(directory, "convex.txt"), convex);
        string materials = MaterialsText();
        RejectMachinePaths(materials, reference);
        File.WriteAllText(Path.Combine(directory, "materials.txt"), materials);
        string resizeCells = ResizeCellsText();
        RejectMachinePaths(resizeCells, reference);
        File.WriteAllText(Path.Combine(directory, "resize-cells.txt"), resizeCells);
        string landingRay = LandingRayText();
        RejectMachinePaths(landingRay, reference);
        File.WriteAllText(Path.Combine(directory, "landing-ray.txt"), landingRay);
        string rezRay = RezRayText();
        RejectMachinePaths(rezRay, reference);
        File.WriteAllText(Path.Combine(directory, "rez-ray.txt"), rezRay);
        string hullFallback = HullFallbackText();
        RejectMachinePaths(hullFallback, reference);
        File.WriteAllText(Path.Combine(directory, "hull-fallback.txt"), hullFallback);
        string complexity = ComplexityText();
        RejectMachinePaths(complexity, reference);
        File.WriteAllText(Path.Combine(directory, "complexity.txt"), complexity);
        string floatOnWater = FloatOnWaterText();
        RejectMachinePaths(floatOnWater, reference);
        File.WriteAllText(Path.Combine(directory, "float-on-water.txt"), floatOnWater);
        string rayBudgets = RayBudgetsText();
        RejectMachinePaths(rayBudgets, reference);
        File.WriteAllText(Path.Combine(directory, "ray-budgets.txt"), rayBudgets);
        string avatarStand = AvatarStandText();
        RejectMachinePaths(avatarStand, reference);
        File.WriteAllText(Path.Combine(directory, "avatar-stand.txt"), avatarStand);
        string avatarWalk = AvatarWalkText();
        RejectMachinePaths(avatarWalk, reference);
        File.WriteAllText(Path.Combine(directory, "avatar-walk.txt"), avatarWalk);
        string avatarStandUpInside = AvatarStandUpInsideText();
        RejectMachinePaths(avatarStandUpInside, reference);
        File.WriteAllText(Path.Combine(directory, "avatar-stand-up-inside.txt"), avatarStandUpInside);
        string avatarPushes = AvatarPushesText();
        RejectMachinePaths(avatarPushes, reference);
        File.WriteAllText(Path.Combine(directory, "avatar-pushes.txt"), avatarPushes);
        string avatarRun = AvatarRunText();
        RejectMachinePaths(avatarRun, reference);
        File.WriteAllText(Path.Combine(directory, "avatar-run.txt"), avatarRun);
        string avatarBuoyancyOne = AvatarBuoyancyText("avatar-buoyancy-1");
        RejectMachinePaths(avatarBuoyancyOne, reference);
        File.WriteAllText(Path.Combine(directory, "avatar-buoyancy-1.txt"), avatarBuoyancyOne);
        string avatarBuoyancyHalf = AvatarBuoyancyText("avatar-buoyancy-half");
        RejectMachinePaths(avatarBuoyancyHalf, reference);
        File.WriteAllText(Path.Combine(directory, "avatar-buoyancy-half.txt"), avatarBuoyancyHalf);
        string avatarFlyBuoyancy = AvatarFlyBuoyancyText();
        RejectMachinePaths(avatarFlyBuoyancy, reference);
        File.WriteAllText(Path.Combine(directory, "avatar-fly-buoyancy.txt"), avatarFlyBuoyancy);
        string avatarFlyNoBuoyancy = AvatarFlyNoBuoyancyText();
        RejectMachinePaths(avatarFlyNoBuoyancy, reference);
        File.WriteAllText(Path.Combine(directory, "avatar-fly-buoyancy-0.txt"), avatarFlyNoBuoyancy);
        // Q574 (P3.87): the same list the manifest above reads, so the two
        // cannot drift, then the movement guard's probe.
        foreach ((string file, string scenario, float modifier) in SpeedModifierChannels)
        {
            string avatarModifier = AvatarModifierText(scenario, modifier);
            RejectMachinePaths(avatarModifier, reference);
            File.WriteAllText(Path.Combine(directory, file + ".txt"), avatarModifier);
        }
        string avatarGuard = AvatarGuardText();
        RejectMachinePaths(avatarGuard, reference);
        File.WriteAllText(Path.Combine(directory, "avatar-guard.txt"), avatarGuard);
        string avatarJump = AvatarJumpText();
        RejectMachinePaths(avatarJump, reference);
        File.WriteAllText(Path.Combine(directory, "avatar-jump.txt"), avatarJump);
        string avatarJumpAir = AvatarJumpAirText();
        RejectMachinePaths(avatarJumpAir, reference);
        File.WriteAllText(Path.Combine(directory, "avatar-jump-air.txt"), avatarJumpAir);
        string terrainLift = TerrainLiftText();
        RejectMachinePaths(terrainLift, reference);
        File.WriteAllText(Path.Combine(directory, "terrain-lift.txt"), terrainLift);
        string avatarFlyUp = AvatarFlyUpText();
        RejectMachinePaths(avatarFlyUp, reference);
        File.WriteAllText(Path.Combine(directory, "avatar-fly-up.txt"), avatarFlyUp);
        string avatarFlyDown = AvatarFlyDownText();
        RejectMachinePaths(avatarFlyDown, reference);
        File.WriteAllText(Path.Combine(directory, "avatar-fly-down.txt"), avatarFlyDown);
        string avatarFlyToWalk = AvatarFlyToWalkText();
        RejectMachinePaths(avatarFlyToWalk, reference);
        File.WriteAllText(Path.Combine(directory, "avatar-fly-to-walk.txt"), avatarFlyToWalk);
        string avatarMass = AvatarMassText();
        RejectMachinePaths(avatarMass, reference);
        File.WriteAllText(Path.Combine(directory, "avatar-mass.txt"), avatarMass);
        // Q148 (P3.14b): the platform stand and drop, the stand at the walkable
        // and steep slopes, the staircase and the loose-object gate probe.
        string avatarPlatform = AvatarPlatformText();
        RejectMachinePaths(avatarPlatform, reference);
        File.WriteAllText(Path.Combine(directory, "avatar-platform.txt"), avatarPlatform);
        string avatarPlatformDrop = AvatarPlatformDropText();
        RejectMachinePaths(avatarPlatformDrop, reference);
        File.WriteAllText(Path.Combine(directory, "avatar-platform-drop.txt"), avatarPlatformDrop);
        string avatarStand15 = AvatarStandWalkableText();
        RejectMachinePaths(avatarStand15, reference);
        File.WriteAllText(Path.Combine(directory, "avatar-stand-15.txt"), avatarStand15);
        string avatarStand60 = AvatarStandSteepText();
        RejectMachinePaths(avatarStand60, reference);
        File.WriteAllText(Path.Combine(directory, "avatar-stand-60.txt"), avatarStand60);
        string avatarStairs = AvatarStairsText();
        RejectMachinePaths(avatarStairs, reference);
        File.WriteAllText(Path.Combine(directory, "avatar-stairs.txt"), avatarStairs);
        string avatarLooseGate = AvatarLooseGateText();
        RejectMachinePaths(avatarLooseGate, reference);
        File.WriteAllText(Path.Combine(directory, "avatar-loose-gate.txt"), avatarLooseGate);
        // Q195 (P3.75): the two shuttle channels — the rider on the keyframed
        // deck, standing and dropped.
        string shuttleStand = AvatarShuttleStandText();
        RejectMachinePaths(shuttleStand, reference);
        File.WriteAllText(Path.Combine(directory, "shuttle-keyframed-0.txt"), shuttleStand);
        string shuttleDrop = AvatarShuttleDropText();
        RejectMachinePaths(shuttleDrop, reference);
        File.WriteAllText(Path.Combine(directory, "shuttle-keyframed-2.5-drop2.6.txt"), shuttleDrop);
        string sitRay = SitRayText();
        RejectMachinePaths(sitRay, reference);
        File.WriteAllText(Path.Combine(directory, "sit-ray.txt"), sitRay);
        string inertia = InertiaText();
        RejectMachinePaths(inertia, reference);
        File.WriteAllText(Path.Combine(directory, "inertia.txt"), inertia);
        string fastBody = FastBodyText();
        RejectMachinePaths(fastBody, reference);
        File.WriteAllText(Path.Combine(directory, "fast-body.txt"), fastBody);
        string shapeType = ShapeTypeText();
        RejectMachinePaths(shapeType, reference);
        File.WriteAllText(Path.Combine(directory, "shape-type.txt"), shapeType);
        string pushBox = PushBoxText();
        RejectMachinePaths(pushBox, reference);
        File.WriteAllText(Path.Combine(directory, "push-box.txt"), pushBox);
        string pushScale = PushScaleText();
        RejectMachinePaths(pushScale, reference);
        File.WriteAllText(Path.Combine(directory, "push-scale.txt"), pushScale);
        string angularLock = AngularLockText();
        RejectMachinePaths(angularLock, reference);
        File.WriteAllText(Path.Combine(directory, "angular-lock.txt"), angularLock);
        string avatarMarker = AvatarMarkerText();
        RejectMachinePaths(avatarMarker, reference);
        File.WriteAllText(Path.Combine(directory, "avatar-marker.txt"), avatarMarker);
        string avatarSize = AvatarSizeText();
        RejectMachinePaths(avatarSize, reference);
        File.WriteAllText(Path.Combine(directory, "avatar-size.txt"), avatarSize);
        // Q150 (P3.14d): the avatar position set.
        string avatarPosition = AvatarPositionText();
        RejectMachinePaths(avatarPosition, reference);
        File.WriteAllText(Path.Combine(directory, "avatar-position.txt"), avatarPosition);
        // Q161 (P3.20b): the boat channel, the vehicle envelope's C# side.
        string boat = BoatText();
        RejectMachinePaths(boat, reference);
        File.WriteAllText(Path.Combine(directory, "boat.txt"), boat);
        string scriptForce = ScriptForceText();
        RejectMachinePaths(scriptForce, reference);
        File.WriteAllText(Path.Combine(directory, "script-force.txt"), scriptForce);
        // Q162 (P3.20c): the carturn channel, the angular motor's integrated run.
        string carturn = CarTurnText();
        RejectMachinePaths(carturn, reference);
        File.WriteAllText(Path.Combine(directory, "carturn.txt"), carturn);
        // Q164 (P3.21b): the attract channels, the vertical attractor's
        // integrated return under the two perturbations the row names.
        string attractRoll = AttractRollText();
        RejectMachinePaths(attractRoll, reference);
        File.WriteAllText(Path.Combine(directory, "attract-roll.txt"), attractRoll);
        string attractPitch = AttractPitchText();
        RejectMachinePaths(attractPitch, reference);
        File.WriteAllText(Path.Combine(directory, "attract-pitch.txt"), attractPitch);
        string castRayTerrain = CastRayTerrainText();
        RejectMachinePaths(castRayTerrain, reference);
        File.WriteAllText(Path.Combine(directory, "cast-ray-terrain.txt"), castRayTerrain);
    }


    // Create-time flags on one rate-0 scene (JoltScene.Simulate 2798-2811,
    // JoltPrim selection 1856-1894, ApplyCollisionLayer 2257-2267).
    // Ten heartbeats so beat 9 is read before the tenth step. Two reads must match.
    const float FlagsDuration = 10f / 11f;

    static string TargetTrajectoryText()
    {
        string first = CaptureTargetTrajectory();
        string second = CaptureTargetTrajectory();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("target trajectory differed between two reads");
        return first;
    }

    static string CaptureTargetTrajectory()
    {
        var phases = new (string Name, int Count, Action<PhysicsActor, PhysicsScene> Apply, string Detail)[]
        {
            ("wake", 1, (_, _) => { }, ""),
            ("move", 2, (actor, _) =>
            {
                actor.PIDTau = 0.5f;
                actor.PIDTarget = new Vector3(130f, 128f, 40f);
                actor.PIDActive = true;
            }, F(130f) + " " + F(128f) + " " + F(40f) + " tau " + F(0.5f)),
            ("cancel", 1, (actor, _) => actor.PIDActive = false, ""),
            ("hover", 2, (actor, _) => ArmHover(actor, 15f, false), F(15f) + " tau " + F(0.5f) + " repel 0"),
            ("hover", 2, (actor, _) => ArmHover(actor, 8f, false), F(8f) + " tau " + F(0.5f) + " repel 0"),
            ("hover", 2, (actor, _) => ArmHover(actor, 30f, true), F(30f) + " tau " + F(0.5f) + " repel 1"),
            ("hover", 1, (actor, _) => ArmHover(actor, 2f, true), F(2f) + " tau " + F(0.5f) + " repel 1"),
            ("grab", 2, (actor, _) =>
            {
                actor.PIDActive = true;
                actor.Grabbed = true;
            }, ""),
            ("release", 1, (actor, _) => actor.Grabbed = false, ""),
            ("spin", 3, (actor, _) =>
            {
                actor.RotationalVelocity = new Vector3(0f, 0f, 1f);
                actor.PIDActive = true;
                actor.Grabbed = true;
            }, F(0f) + " " + F(0f) + " " + F(1f)),
            ("mode", 2, (_, scene) => SetBasicForces(scene, "SecondLife"), "SecondLife"),
            ("cancel", 1, (actor, _) => actor.PIDActive = false, ""),
            ("hover", 4, (actor, _) => ArmHover(actor, 15f, false), F(15f) + " tau " + F(0.5f) + " repel 0"),
            ("mode", 1, (_, scene) => SetBasicForces(scene, "InWorldz"), "InWorldz"),
            ("cancel-hover", 1, (actor, _) => actor.PIDHoverActive = false, ""),
            // Spin left the body grabbed. Release so the last move is the
            // InWorldz spring, which stops inside 0.05 m, not the grab drag.
            ("release", 1, (actor, _) => actor.Grabbed = false, ""),
            ("move", 90, (actor, _) =>
            {
                // Tau 0.2. The approach creeps inside 0.05 m, so the hold runs
                // until the speed is under the 0.01 m/s settle.
                // Tau 0.5 is still the first move; that one is cancelled while moving.
                actor.PIDTau = 0.2f;
                actor.PIDTarget = new Vector3(130f, 128f, 40f);
                actor.PIDActive = true;
            }, F(130f) + " " + F(128f) + " " + F(40f) + " tau " + F(0.2f)),
            // The settle stays the InWorldz move. These steps are after it.
            // Water is raised above the flat ground and the hover measures water.
            ("cancel", 1, (actor, _) => actor.PIDActive = false, ""),
            ("mode", 1, (_, scene) => SetBasicForces(scene, "SecondLife"), "SecondLife"),
            ("hover", 2, (actor, scene) =>
            {
                scene.SetWaterLevel(30f);
                actor.PIDHoverType = PIDHoverType.Water;
                actor.PIDHoverRepel = false;
                actor.PIDHoverTau = 0.5f;
                actor.PIDHoverHeight = 2f;
                actor.PIDHoverActive = true;
            }, F(2f) + " tau " + F(0.5f) + " repel 0 water " + F(30f)),
        };
        int counted = 0;
        foreach (var phase in phases)
            counted += phase.Count;
        if (counted < 1 || counted > 128)
            throw new InvalidOperationException("target phases were " + counted.ToString(CultureInfo.InvariantCulture));

        PhysicsActor actor = null;
        float heartbeat = 0f, damping = 0f, maxSpeed = 0f, scriptGravity = 0f, ground = 0f, water = 0f;
        float startX = 0f, startY = 0f, startZ = 0f, halfX = 0f, halfY = 0f, halfZ = 0f;
        float gravityX = 0f, gravityY = 0f, gravityZ = 0f;
        int collisionSteps = 0;
        var shots = new List<string>();
        var scenario = new Scenario
        {
            Name = "targets",
            Description = "One physical box under move, hover, repel, grab and the Second Life spring.",
            DefaultDuration = _ => (counted + 1) / 45f,
            Setup = run =>
            {
                object scene = run.PhysicsScene;
                object gravity = Member(scene, "DefaultGravity");
                gravityX = Component(gravity, "X");
                gravityY = Component(gravity, "Y");
                gravityZ = Component(gravity, "Z");
                damping = (float)Member(scene, "PrimLinearDamping");
                maxSpeed = (float)Member(scene, "BodyMaxLinearSpeed");
                collisionSteps = (int)Member(scene, "CollisionSteps");
                water = (float)Member(scene, "WaterLevel");
                heartbeat = (float)run.Dt;
                float here = TerrainAt(scene, 128f, 128f);
                float east = TerrainAt(scene, 132f, 128f);
                float north = TerrainAt(scene, 128f, 132f);
                if (here != east || here != north)
                    throw new InvalidOperationException("target ground is not flat");
                ground = here;
                PrimitiveBaseShape box = PrimitiveBaseShape.CreateBox();
                actor = run.AddPart(box, new Vector3(1f, 1f, 1f), new Vector3(128f, 128f, 40f), Quaternion.Identity, true, 7101);
                if (actor == null)
                    throw new InvalidOperationException("target prim was not created");
                run.Actor = actor;
                startX = actor.Position.X;
                startY = actor.Position.Y;
                startZ = actor.Position.Z;
                halfX = actor.Size.X * 0.5f;
                halfY = actor.Size.Y * 0.5f;
                halfZ = actor.Size.Z * 0.5f;
                scriptGravity = (float)Member(actor, "ScriptGravityFactor");
            },
            Input = run =>
            {
                if (actor == null)
                    throw new InvalidOperationException("target prim was not created");
                int done = run.Heartbeats;
                if (done > 0 && done <= counted)
                    shots.Add(FormatShot(actor, done - 1, PhaseName(phases, done - 1)));
                if (done < counted)
                    ApplyPhase(phases, actor, run.PhysicsScene, done);
            },
        };
        var options = new HarnessOptions
        {
            RateHz = 45,
            PhysicsRateHz = 0,
            Duration = (counted + 1) / 45f,
            WarmUpStep = false,
        };
        RunResult result = Harness.Run(scenario, options);
        if (result.PhysicsRateHz != 0)
            throw new InvalidOperationException("target physics rate was " + result.PhysicsRateHz.ToString("R", CultureInfo.InvariantCulture));
        if (shots.Count != counted)
            throw new InvalidOperationException("target samples were " + shots.Count.ToString(CultureInfo.InvariantCulture));
        if (collisionSteps < 1 || collisionSteps > 16)
            throw new InvalidOperationException("target collision steps were " + collisionSteps.ToString(CultureInfo.InvariantCulture));

        var text = new StringBuilder();
        text.Append("format 1\n");
        text.Append("channel harness\n");
        text.Append("scenario targets\n");
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("source JoltPrim.Targets.cs 109-115\n");
        text.Append("source JoltPrim.Targets.cs 164-170\n");
        text.Append("source JoltPrim.Targets.cs 264-275\n");
        text.Append("source JoltPrim.Targets.cs 384-407\n");
        text.Append("source BasicForcesStepProvider.cs 247-317\n");
        text.Append("source BasicForcesStepProvider.cs 384-415\n");
        text.Append("source BasicForcesStepProvider.cs 417-441\n");
        text.Append("source BasicForcesStepProvider.cs 255-260\n");
        text.Append("source HalcyonBasicForces.cs 64-68\n");
        text.Append("source VehicleSpring.cs 69-81\n");
        text.Append("heartbeat ").Append(F(heartbeat)).Append('\n');
        text.Append("collision_steps ").Append(collisionSteps.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("gravity ").Append(F(gravityX)).Append(' ').Append(F(gravityY)).Append(' ').Append(F(gravityZ)).Append('\n');
        text.Append("linear_damping ").Append(F(damping)).Append('\n');
        text.Append("max_linear_speed ").Append(F(maxSpeed)).Append('\n');
        text.Append("script_gravity ").Append(F(scriptGravity)).Append('\n');
        text.Append("ground ").Append(F(ground)).Append('\n');
        text.Append("water ").Append(F(water)).Append('\n');
        text.Append("hover_measure Ground\n");
        text.Append("start ").Append(F(startX)).Append(' ').Append(F(startY)).Append(' ').Append(F(startZ)).Append('\n');
        text.Append("half ").Append(F(halfX)).Append(' ').Append(F(halfY)).Append(' ').Append(F(halfZ)).Append('\n');
        text.Append("terrain not_off_grid\n");
        text.Append("vehicle not_used\n");
        text.Append("native stepped\n");
        text.Append("phases ").Append(phases.Length.ToString(CultureInfo.InvariantCulture)).Append('\n');
        foreach (var phase in phases)
        {
            text.Append("phase ").Append(phase.Name);
            if (phase.Detail.Length > 0)
                text.Append(' ').Append(phase.Detail);
            text.Append(" steps ").Append(phase.Count.ToString(CultureInfo.InvariantCulture)).Append('\n');
        }
        text.Append("samples ").Append(shots.Count.ToString(CultureInfo.InvariantCulture)).Append('\n');
        foreach (string shot in shots)
            text.Append(shot);
        return text.ToString();
    }

    // One Second Life ground hover over the harness ramp. CollisionSteps is 1,
    // so the spring samples the ground once at the body and once a slice ahead.
    // The two heights differ. The body starts clear of the surface.
    static string HoverGroundText(bool alongX)
    {
        const float slope = 15f;
        PhysicsActor actor = null;
        float heartbeat = 0f, damping = 0f, maxSpeed = 0f, scriptGravity = 0f, water = 0f;
        float gravityX = 0f, gravityY = 0f, gravityZ = 0f;
        int collisionSteps = 0;
        float startX = 0f, startY = 0f, startZ = 0f;
        float velX = 0f, velY = 0f, velZ = 0f;
        float halfX = 0f, halfY = 0f, halfZ = 0f;
        float groundNow = 0f, groundNext = 0f;
        float endX = 0f, endY = 0f, endZ = 0f;
        float endVx = 0f, endVy = 0f, endVz = 0f;
        float endWx = 0f, endWy = 0f, endWz = 0f;
        float endGravity = 0f;
        const float hoverHeight = 2f;
        const float hoverTau = 0.5f;
        bool captured = false;
        var scenario = new Scenario
        {
            Name = alongX ? "hover-ground-east" : "hover-ground",
            Description = alongX
                ? "One ground hover over the transposed harness ramp, one collision step."
                : "One ground hover over the harness ramp, one collision step.",
            DefaultDuration = _ => 2f / 45f,
            UsesSlope = true,
            Slopes = new[] { slope },
            World = s =>
            {
                float[] map = Course.Heightmap(s);
                if (!alongX)
                    return (map, Course.Water);
                var turned = new float[map.Length];
                for (int row = 0; row < Course.Size; row++)
                    for (int column = 0; column < Course.Size; column++)
                        turned[row * Course.Size + column] = map[column * Course.Size + row];
                return (turned, Course.Water);
            },
            Setup = run =>
            {
                object scene = run.PhysicsScene;
                SetBasicForces(run.PhysicsScene, "SecondLife");
                object gravity = Member(scene, "DefaultGravity");
                gravityX = Component(gravity, "X");
                gravityY = Component(gravity, "Y");
                gravityZ = Component(gravity, "Z");
                damping = (float)Member(scene, "PrimLinearDamping");
                maxSpeed = (float)Member(scene, "BodyMaxLinearSpeed");
                collisionSteps = (int)Member(scene, "CollisionSteps");
                water = (float)Member(scene, "WaterLevel");
                heartbeat = (float)run.Dt;
                float along = 50f;
                float across = 128f;
                float x = alongX ? along : across;
                float y = alongX ? across : along;
                float ground = TerrainAt(scene, x, y);
                PrimitiveBaseShape box = PrimitiveBaseShape.CreateBox();
                actor = run.AddPart(box, new Vector3(1f, 1f, 1f), new Vector3(x, y, ground + 8f), Quaternion.Identity, true, 7201);
                if (actor == null)
                    throw new InvalidOperationException("hover-ground prim was not created");
                run.Actor = actor;
                run.ActorSize = new Vector3(1f, 1f, 1f);
                actor.Velocity = alongX ? new Vector3(4f, 0f, 0f) : new Vector3(0f, 4f, 0f);
                actor.PIDHoverType = PIDHoverType.Ground;
                actor.PIDHoverRepel = false;
                actor.PIDHoverTau = hoverTau;
                actor.PIDHoverHeight = hoverHeight;
                actor.PIDHoverActive = true;
                scriptGravity = (float)Member(actor, "ScriptGravityFactor");
                startX = actor.Position.X;
                startY = actor.Position.Y;
                startZ = actor.Position.Z;
                velX = actor.Velocity.X;
                velY = actor.Velocity.Y;
                velZ = actor.Velocity.Z;
                halfX = actor.Size.X * 0.5f;
                halfY = actor.Size.Y * 0.5f;
                halfZ = actor.Size.Z * 0.5f;
                if (collisionSteps < 1)
                    throw new InvalidOperationException("hover-ground collision steps were " + collisionSteps.ToString(CultureInfo.InvariantCulture));
                float slice = heartbeat / collisionSteps;
                groundNow = TerrainAt(scene, startX, startY);
                groundNext = TerrainAt(scene, startX + velX * slice, startY + velY * slice);
                if (groundNow == groundNext)
                    throw new InvalidOperationException("hover ground did not change between the two samples");
            },
            Input = run =>
            {
                if (captured || actor == null || run.Heartbeats != 1)
                    return;
                endX = actor.Position.X;
                endY = actor.Position.Y;
                endZ = actor.Position.Z;
                endVx = actor.Velocity.X;
                endVy = actor.Velocity.Y;
                endVz = actor.Velocity.Z;
                endWx = actor.RotationalVelocity.X;
                endWy = actor.RotationalVelocity.Y;
                endWz = actor.RotationalVelocity.Z;
                endGravity = GravityFactorOf(actor);
                captured = true;
            },
        };
        var options = new HarnessOptions
        {
            RateHz = 45,
            PhysicsRateHz = 0,
            Duration = 2f / 45f,
            SlopeDeg = slope,
            WarmUpStep = true,
        };
        options.Jolt["CollisionSteps"] = "1";
        options.Jolt["PrimLinearDamping"] = "5";
        RunResult result = Harness.Run(scenario, options);
        if (!captured)
            throw new InvalidOperationException("hover-ground sample was not captured");
        if (result.PhysicsRateHz != 0)
            throw new InvalidOperationException("hover-ground physics rate was " + result.PhysicsRateHz.ToString("R", CultureInfo.InvariantCulture));
        if (collisionSteps != 1)
            throw new InvalidOperationException("hover-ground collision steps were " + collisionSteps.ToString(CultureInfo.InvariantCulture));
        float slopeTan = MathF.Tan(slope * MathF.PI / 180f);
        var text = new StringBuilder();
        text.Append("format 1\n");
        text.Append("channel harness\n");
        text.Append("scenario ").Append(alongX ? "hover-ground-east" : "hover-ground").Append('\n');
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("source JoltScene.cs 197-209\n");
        text.Append("source JoltPrim.Targets.cs 366-380\n");
        text.Append("source BasicForcesStepProvider.cs 417-441\n");
        text.Append("source Tests/JoltPhysicsHarness/Harness.cs 393-398\n");
        text.Append("heartbeat ").Append(F(heartbeat)).Append('\n');
        text.Append("collision_steps ").Append(collisionSteps.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("gravity ").Append(F(gravityX)).Append(' ').Append(F(gravityY)).Append(' ').Append(F(gravityZ)).Append('\n');
        text.Append("linear_damping ").Append(F(damping)).Append('\n');
        text.Append("max_linear_speed ").Append(F(maxSpeed)).Append('\n');
        text.Append("script_gravity ").Append(F(scriptGravity)).Append('\n');
        text.Append("water ").Append(F(water)).Append('\n');
        text.Append("level ").Append(F(Course.Ground)).Append('\n');
        text.Append("bottom_y ").Append(F(Course.RampBottomY)).Append('\n');
        text.Append("top_y ").Append(F(Course.RampTopY)).Append('\n');
        text.Append("slope_tan ").Append(F(slopeTan)).Append('\n');
        text.Append("side ").Append(Course.Size.ToString(CultureInfo.InvariantCulture)).Append('\n');
        if (alongX)
            text.Append("axis x\n");
        text.Append("hover_height ").Append(F(hoverHeight)).Append('\n');
        text.Append("hover_tau ").Append(F(hoverTau)).Append('\n');
        text.Append("start ").Append(F(startX)).Append(' ').Append(F(startY)).Append(' ').Append(F(startZ)).Append('\n');
        text.Append("velocity ").Append(F(velX)).Append(' ').Append(F(velY)).Append(' ').Append(F(velZ)).Append('\n');
        text.Append("half ").Append(F(halfX)).Append(' ').Append(F(halfY)).Append(' ').Append(F(halfZ)).Append('\n');
        text.Append("ground_now ").Append(F(groundNow)).Append('\n');
        text.Append("ground_next ").Append(F(groundNext)).Append('\n');
        text.Append("sample_position ").Append(F(endX)).Append(' ').Append(F(endY)).Append(' ').Append(F(endZ)).Append('\n');
        text.Append("sample_velocity ").Append(F(endVx)).Append(' ').Append(F(endVy)).Append(' ').Append(F(endVz)).Append('\n');
        text.Append("sample_angular ").Append(F(endWx)).Append(' ').Append(F(endWy)).Append(' ').Append(F(endWz)).Append('\n');
        text.Append("sample_gravity ").Append(F(endGravity)).Append('\n');
        return text.ToString();
    }

    static void ArmHover(PhysicsActor actor, float height, bool repel)
    {
        actor.PIDHoverType = PIDHoverType.Ground;
        actor.PIDHoverRepel = repel;
        actor.PIDHoverTau = 0.5f;
        actor.PIDHoverHeight = height;
        actor.PIDHoverActive = true;
    }

    static void SetBasicForces(PhysicsScene scene, string name)
    {
        object config = Member(scene, "_joltConfig");
        FieldInfo field = config.GetType().GetField("BasicForcesBehaviour")
            ?? throw new InvalidOperationException("BasicForcesBehaviour is missing");
        object value = Enum.Parse(field.FieldType, name);
        field.SetValue(config, value);
    }

    static float TerrainAt(object scene, float x, float y)
    {
        object value = scene.GetType().GetMethod("TerrainHeightAt", Inst)?.Invoke(scene, new object[] { x, y })
            ?? throw new InvalidOperationException("TerrainHeightAt is missing");
        return value is float height ? height : throw new InvalidOperationException("TerrainHeightAt is not a float");
    }

    static string PhaseName((string Name, int Count, Action<PhysicsActor, PhysicsScene> Apply, string Detail)[] phases, int step)
    {
        int cursor = 0;
        foreach (var phase in phases)
        {
            if (step < cursor + phase.Count)
                return phase.Name;
            cursor += phase.Count;
        }
        throw new InvalidOperationException("target step was " + step.ToString(CultureInfo.InvariantCulture));
    }

    static void ApplyPhase((string Name, int Count, Action<PhysicsActor, PhysicsScene> Apply, string Detail)[] phases, PhysicsActor actor, PhysicsScene scene, int step)
    {
        int cursor = 0;
        foreach (var phase in phases)
        {
            if (step == cursor)
            {
                phase.Apply(actor, scene);
                return;
            }
            if (step < cursor + phase.Count)
                return;
            cursor += phase.Count;
        }
    }

    static string FormatShot(PhysicsActor actor, int index, string phase)
    {
        var text = new StringBuilder();
        text.Append("sample ").Append(index.ToString(CultureInfo.InvariantCulture)).Append(" phase ").Append(phase).Append('\n');
        text.Append("position ").Append(F(actor.Position.X)).Append(' ').Append(F(actor.Position.Y)).Append(' ').Append(F(actor.Position.Z)).Append('\n');
        text.Append("velocity ").Append(F(actor.Velocity.X)).Append(' ').Append(F(actor.Velocity.Y)).Append(' ').Append(F(actor.Velocity.Z)).Append('\n');
        text.Append("angular ").Append(F(actor.RotationalVelocity.X)).Append(' ').Append(F(actor.RotationalVelocity.Y)).Append(' ').Append(F(actor.RotationalVelocity.Z)).Append('\n');
        text.Append("gravity ").Append(F(GravityFactorOf(actor))).Append('\n');
        AppendPlan(text, actor);
        return text.ToString();
    }

    static void AppendPlan(StringBuilder text, PhysicsActor actor)
    {
        object plan = actor.GetType().GetField("_basicForces", Inst)?.GetValue(actor);
        if (plan == null)
        {
            text.Append("move 0\nhover 0\ngrab 0\ninworldz 1\n");
            return;
        }
        text.Append("move ").Append(Flag(plan, "Move")).Append('\n');
        text.Append("hover ").Append(Flag(plan, "Hover")).Append('\n');
        text.Append("grab ").Append(Flag(plan, "Grab")).Append('\n');
        text.Append("inworldz ").Append(Flag(plan, "InWorldz")).Append('\n');
    }

    static string Flag(object target, string name) => Member(target, name) is bool value && value ? "1" : "0";

    // The body record's GravityFactor changes only in SetBodyGravityFactor.
    // A step listener writes the live factor through the body interface and
    // leaves that record where LetGo or creation last put it (JoltPhysicsBackend.cs
    // 2782-2792, StepForceProvider.cs 86-90). The trajectory reads the live factor.
    static float GravityFactorOf(PhysicsActor actor)
    {
        object body = Member(actor, "_body");
        uint handle = (uint)Member(body, "Value");
        object backend = Member(actor, "_backend");
        object table = Member(backend, "_bodies");
        MethodInfo tryGet = table.GetType().GetMethod("TryGet")
            ?? throw new InvalidOperationException("TryGet is missing");
        object[] args = { handle, null };
        if (tryGet.Invoke(table, args) is not bool found || !found || args[1] == null)
            throw new InvalidOperationException("body record is missing");
        uint native = (uint)Member(args[1], "NativeBodyId");
        object iface = Member(backend, "_bodyInterface");
        MethodInfo get = iface.GetType().GetMethod("GetGravityFactor")
            ?? throw new InvalidOperationException("GetGravityFactor is missing");
        ParameterInfo parameter = get.GetParameters().FirstOrDefault()
            ?? throw new InvalidOperationException("GetGravityFactor has no body");
        Type bodyId = parameter.ParameterType.IsByRef
            ? parameter.ParameterType.GetElementType()
            : parameter.ParameterType;
        object id = Activator.CreateInstance(bodyId, native)
            ?? throw new InvalidOperationException("body id was not created");
        object value = get.Invoke(iface, new[] { id })
            ?? throw new InvalidOperationException("GetGravityFactor returned nothing");
        return value is float factor ? factor : throw new InvalidOperationException("GetGravityFactor is not a float");
    }

    static string BodyFlagsText()
    {
        string first = CaptureBodyFlags();
        string second = CaptureBodyFlags();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("body flags differed between two reads");
        string leave = LeavingText();
        return first + leave;
    }

    // One heartbeat. The second box starts at 37.76 m, touching the detector, and leaves during the six slices.
    const float LeavingCentre = 37.76f;
    const float LeavingDuration = 2f / 11f;

    static string LeavingText()
    {
        string first = CaptureLeaving();
        string second = CaptureLeaving();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("leaving contact differed between two reads");
        return first;
    }

    static string CaptureBodyFlags()
    {
        var snaps = new List<FlagSnap>();
        var watched = new List<(string Name, PhysicsActor Actor)>();
        var events = new Dictionary<PhysicsActor, int>();
        PhysicsActor solidSlab = null;
        PhysicsActor phantomSlab = null;
        float gravityX = float.NaN, gravityY = float.NaN, gravityZ = float.NaN;
        float linearDamping = float.NaN, heartbeat = float.NaN;
        int collisionSteps = -1;

        void Watch(string name, PhysicsActor actor)
        {
            events[actor] = 0;
            actor.OnCollisionUpdate += _ => events[actor] = events[actor] + 1;
            watched.Add((name, actor));
        }

        void Snapshot(int beat)
        {
            foreach ((string name, PhysicsActor actor) in watched)
                snaps.Add(FlagSnap.Read(name, beat, actor, events[actor]));
        }

        var scenario = new Scenario
        {
            Name = "body-flags",
            Description = "Create-time body flags: stay, fall, phantom through a static box, volume detect, selected.",
            DefaultDuration = _ => FlagsDuration,
            Setup = run =>
            {
                object scene = run.PhysicsScene;
                object gravity = Member(scene, "DefaultGravity");
                gravityX = Component(gravity, "X");
                gravityY = Component(gravity, "Y");
                gravityZ = Component(gravity, "Z");
                linearDamping = (float)Member(scene, "PrimLinearDamping");
                collisionSteps = (int)Member(scene, "CollisionSteps");
                heartbeat = (float)run.Dt;
                PrimitiveBaseShape box = PrimitiveBaseShape.CreateBox();
                PhysicsActor stay = run.AddPart(box, new Vector3(1f, 1f, 1f), new Vector3(40f, 40f, 30f), Quaternion.Identity, false, 5101);
                PhysicsActor fall = run.AddPart(box, new Vector3(1f, 1f, 1f), new Vector3(80f, 40f, 30.5f), Quaternion.Identity, true, 5102);
                solidSlab = run.AddPart(box, new Vector3(3f, 3f, 0.5f), new Vector3(120f, 40f, 27.75f), Quaternion.Identity, false, 5103);
                PhysicsActor solid = run.AddPart(box, new Vector3(1f, 1f, 1f), new Vector3(120f, 40f, 30f), Quaternion.Identity, true, 5104);
                phantomSlab = run.AddPart(box, new Vector3(3f, 3f, 0.5f), new Vector3(160f, 40f, 27.75f), Quaternion.Identity, false, 5105);
                PhysicsActor phantom = run.AddPart(box, new Vector3(1f, 1f, 1f), new Vector3(160f, 40f, 30f), Quaternion.Identity, true, 5106);
                phantom.Phantom = true;
                PhysicsActor detect = run.AddPart(box, new Vector3(4f, 4f, 4f), new Vector3(40f, 120f, 40f), Quaternion.Identity, false, 5107);
                detect.Phantom = true;
                detect.SetVolumeDetect(1);
                PhysicsActor overlap = run.AddPart(box, new Vector3(0.5f, 0.5f, 0.5f), new Vector3(40f, 120f, 40f), Quaternion.Identity, true, 5108);
                PhysicsActor overlapB = run.AddPart(box, new Vector3(0.5f, 0.5f, 0.5f), new Vector3(41f, 120f, 40f), Quaternion.Identity, true, 5110);
                PhysicsActor held = run.AddPart(box, new Vector3(1f, 1f, 1f), new Vector3(80f, 120f, 30.5f), Quaternion.Identity, true, 5109);
                held.Selected = true;
                Watch("stay", stay);
                Watch("fall", fall);
                Watch("slab-solid", solidSlab);
                Watch("solid", solid);
                Watch("slab-phantom", phantomSlab);
                Watch("phantom", phantom);
                Watch("detect", detect);
                Watch("overlap", overlap);
                Watch("overlap-b", overlapB);
                Watch("held", held);
                run.Actor = stay;
                run.ActorSize = stay.Size;
                Snapshot(0);
            },
            Input = run =>
            {
                if (run.Heartbeats == 1 || run.Heartbeats == 2 || run.Heartbeats == 9)
                    Snapshot(run.Heartbeats);
            },
        };
        var options = new HarnessOptions
        {
            PhysicsRateHz = 0,
            Duration = FlagsDuration,
            WarmUpStep = false,
        };
        RunResult result = Harness.Run(scenario, options);
        if (result.PhysicsRateHz != 0)
            throw new InvalidOperationException("body flags physics rate was " + result.PhysicsRateHz.ToString("R", CultureInfo.InvariantCulture));
        // 10f/11f divided by the 1/11 heartbeat is a hair over 10, so the harness runs 11 frames.
        // Beat 9 is read on the input before frame 10.
        if (result.Samples.Count != 11)
            throw new InvalidOperationException("body flags samples were " + result.Samples.Count.ToString(CultureInfo.InvariantCulture));
        if (solidSlab == null || phantomSlab == null)
            throw new InvalidOperationException("body flags slabs were not created");
        float solidTop = solidSlab.Position.Z + solidSlab.Size.Z * 0.5f;
        float phantomBottom = phantomSlab.Position.Z - phantomSlab.Size.Z * 0.5f;
        RequireFlags(snaps, solidTop, phantomBottom);

        var text = new StringBuilder();
        text.Append("format 1\n");
        text.Append("channel harness\n");
        text.Append("scenario body-flags\n");
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("source_scene JoltScene.cs 2798-2819\n");
        text.Append("source_select JoltPrim.cs 1856-1894\n");
        text.Append("source_layer JoltPrim.cs 2257-2267\n");
        text.Append("source_body JoltPrim.cs 241-245\n");
        text.Append("source_wake JoltPrim.cs 664-668\n");
        text.Append("source_score JoltScene.cs 3135-3154\n");
        text.Append("source_pairs JoltScene.cs 3295-3309\n");
        text.Append("source_count CollisionFrameTracker.cs 113-120\n");
        text.Append("source_persist JoltPhysicsBackend.cs 1628-1635\n");
        text.Append("rate_hz 11\n");
        text.Append("physics_rate_hz 0\n");
        text.Append("samples ").Append(result.Samples.Count.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("beats 0 1 2 9\n");
        text.Append("collision_steps ").Append(collisionSteps.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("gravity ").Append(F(gravityX)).Append(' ').Append(F(gravityY)).Append(' ').Append(F(gravityZ)).Append('\n');
        text.Append("linear_damping ").Append(F(linearDamping)).Append('\n');
        text.Append("heartbeat ").Append(F(heartbeat)).Append('\n');
        text.Append("solid_top ").Append(F(solidTop)).Append('\n');
        text.Append("phantom_bottom ").Append(F(phantomBottom)).Append('\n');
        text.Append("subscribed_required 0\n");
        text.Append("reads 2\n");
        text.Append('\n');
        foreach (FlagSnap snap in snaps)
            text.Append(snap.Line()).Append('\n');
        return text.ToString();
    }

    static string CaptureLeaving()
    {
        var snaps = new List<FlagSnap>();
        var events = new Dictionary<PhysicsActor, int>();
        PhysicsActor detect = null;
        PhysicsActor overlap = null;
        PhysicsActor overlapB = null;

        void Watch(PhysicsActor actor)
        {
            events[actor] = 0;
            actor.OnCollisionUpdate += _ => events[actor] = events[actor] + 1;
        }

        var scenario = new Scenario
        {
            Name = "body-flags-leave",
            Description = "Second box starts at 37.76 m, touching the detector, and leaves during the six collision steps.",
            DefaultDuration = _ => LeavingDuration,
            Setup = run =>
            {
                PrimitiveBaseShape box = PrimitiveBaseShape.CreateBox();
                run.AddPart(box, new Vector3(1f, 1f, 1f), new Vector3(40f, 40f, 30f), Quaternion.Identity, false, 5101);
                run.AddPart(box, new Vector3(1f, 1f, 1f), new Vector3(80f, 40f, 30.5f), Quaternion.Identity, true, 5102);
                run.AddPart(box, new Vector3(3f, 3f, 0.5f), new Vector3(120f, 40f, 27.75f), Quaternion.Identity, false, 5103);
                run.AddPart(box, new Vector3(1f, 1f, 1f), new Vector3(120f, 40f, 30f), Quaternion.Identity, true, 5104);
                run.AddPart(box, new Vector3(3f, 3f, 0.5f), new Vector3(160f, 40f, 27.75f), Quaternion.Identity, false, 5105);
                PhysicsActor phantom = run.AddPart(box, new Vector3(1f, 1f, 1f), new Vector3(160f, 40f, 30f), Quaternion.Identity, true, 5106);
                phantom.Phantom = true;
                detect = run.AddPart(box, new Vector3(4f, 4f, 4f), new Vector3(40f, 120f, 40f), Quaternion.Identity, false, 5107);
                detect.Phantom = true;
                detect.SetVolumeDetect(1);
                overlap = run.AddPart(box, new Vector3(0.5f, 0.5f, 0.5f), new Vector3(40f, 120f, 40f), Quaternion.Identity, true, 5108);
                overlapB = run.AddPart(box, new Vector3(0.5f, 0.5f, 0.5f), new Vector3(41f, 120f, LeavingCentre), Quaternion.Identity, true, 5110);
                PhysicsActor held = run.AddPart(box, new Vector3(1f, 1f, 1f), new Vector3(80f, 120f, 30.5f), Quaternion.Identity, true, 5109);
                held.Selected = true;
                Watch(detect);
                Watch(overlap);
                Watch(overlapB);
                run.Actor = detect;
                run.ActorSize = detect.Size;
            },
            Input = run =>
            {
                if (run.Heartbeats != 1 || detect == null || overlap == null || overlapB == null)
                    return;
                snaps.Add(FlagSnap.Read("leave-detect", 1, detect, events[detect]));
                snaps.Add(FlagSnap.Read("leave-overlap", 1, overlap, events[overlap]));
                snaps.Add(FlagSnap.Read("leave-overlap-b", 1, overlapB, events[overlapB]));
            },
        };
        RunResult result = Harness.Run(scenario, new HarnessOptions
        {
            PhysicsRateHz = 0,
            Duration = LeavingDuration,
            WarmUpStep = false,
        });
        if (result.Samples.Count < 2)
            throw new InvalidOperationException("leaving samples were " + result.Samples.Count.ToString(CultureInfo.InvariantCulture));
        FlagSnap detectSnap = Need(snaps, "leave-detect", 1);
        FlagSnap overlapSnap = Need(snaps, "leave-overlap", 1);
        FlagSnap overlapBSnap = Need(snaps, "leave-overlap-b", 1);
        if (detectSnap.Score != 2f || overlapSnap.Score != 1f || overlapBSnap.Score != 1f
            || detectSnap.Events != 0 || overlapSnap.Events != 0 || overlapBSnap.Events != 0)
            throw new InvalidOperationException(
                "leaving score " + F(detectSnap.Score) + " " + F(overlapSnap.Score) + " " + F(overlapBSnap.Score)
                + " events " + detectSnap.Events.ToString(CultureInfo.InvariantCulture));
        if (MathF.Abs(overlapBSnap.Pos.Z - 37.71276f) > 0.00005f)
            throw new InvalidOperationException("leaving overlap z " + overlapBSnap.Pos.Z.ToString("R", CultureInfo.InvariantCulture));
        var text = new StringBuilder();
        text.Append("leaving 1\n");
        text.Append("leaving_z ").Append(F(LeavingCentre)).Append('\n');
        foreach (FlagSnap snap in snaps)
            text.Append(snap.Line()).Append('\n');
        return text.ToString();
    }

    static void RequireFlags(List<FlagSnap> snaps, float solidTop, float phantomBottom)
    {
        FlagSnap stay0 = Need(snaps, "stay", 0);
        FlagSnap stay9 = Need(snaps, "stay", 9);
        if (stay0.Layer != "Static" || stay0.Motion != "Static" || stay0.Pending || stay0.Awake)
            throw new InvalidOperationException("static box was not created asleep on Static");
        if (!Same(stay0.Pos, stay9.Pos) || !Same(stay9.Vel, Vector3.Zero))
            throw new InvalidOperationException("static box moved");

        FlagSnap fall0 = Need(snaps, "fall", 0);
        FlagSnap fall1 = Need(snaps, "fall", 1);
        FlagSnap fall9 = Need(snaps, "fall", 9);
        if (fall0.Layer != "Dynamic" || fall0.Motion != "Dynamic" || !fall0.Pending || fall0.Awake)
            throw new InvalidOperationException("physical box was not created inert");
        if (fall1.Pending || !fall1.Awake || !(fall1.Pos.Z < fall0.Pos.Z) || !(fall9.Pos.Z < fall1.Pos.Z))
            throw new InvalidOperationException("physical box did not wake and fall " + F(fall0.Pos.Z) + " " + F(fall1.Pos.Z) + " " + F(fall9.Pos.Z));

        FlagSnap phantom0 = Need(snaps, "phantom", 0);
        FlagSnap phantom9 = Need(snaps, "phantom", 9);
        FlagSnap solid9 = Need(snaps, "solid", 9);
        if (phantom0.Layer != "Phantom" || phantom0.Motion != "Dynamic")
            throw new InvalidOperationException("phantom layer was " + phantom0.Layer + " " + phantom0.Motion);
        if (!(phantom9.Pos.Z < phantomBottom) || !(solid9.Pos.Z > solidTop))
            throw new InvalidOperationException(
                "phantom through static failed phantom " + F(phantom9.Pos.Z)
                + " bottom " + F(phantomBottom)
                + " solid " + F(solid9.Pos.Z)
                + " top " + F(solidTop));

        FlagSnap detect0 = Need(snaps, "detect", 0);
        FlagSnap detect1 = Need(snaps, "detect", 1);
        FlagSnap overlap1 = Need(snaps, "overlap", 1);
        FlagSnap overlapB1 = Need(snaps, "overlap-b", 1);
        if (detect0.Layer != "Sensor" || !detect0.Volume || detect0.Wants)
            throw new InvalidOperationException("volume detect was not a sensor");
        if (detect1.Score != 2f || overlap1.Score != 1f || overlapB1.Score != 1f
            || detect1.Subscribed || overlap1.Subscribed || overlapB1.Subscribed
            || detect1.Events != 0 || overlap1.Events != 0 || overlapB1.Events != 0)
            throw new InvalidOperationException(
                "sensor score " + F(detect1.Score) + " " + F(overlap1.Score) + " " + F(overlapB1.Score)
                + " events " + detect1.Events.ToString(CultureInfo.InvariantCulture)
                + " " + overlap1.Events.ToString(CultureInfo.InvariantCulture)
                + " " + overlapB1.Events.ToString(CultureInfo.InvariantCulture));

        FlagSnap detect2 = Need(snaps, "detect", 2);
        FlagSnap overlap2 = Need(snaps, "overlap", 2);
        FlagSnap overlapB2 = Need(snaps, "overlap-b", 2);
        if (detect2.Score != 0f || overlap2.Score != 0f || overlapB2.Score != 0f
            || detect2.Events != 0 || overlap2.Events != 0 || overlapB2.Events != 0)
            throw new InvalidOperationException(
                "continuing score " + F(detect2.Score) + " " + F(overlap2.Score) + " " + F(overlapB2.Score));
        if (MathF.Abs(overlapB2.Pos.Z - 39.82465f) > 0.00005f)
            throw new InvalidOperationException("continuing overlap z " + overlapB2.Pos.Z.ToString("R", CultureInfo.InvariantCulture));

        FlagSnap held0 = Need(snaps, "held", 0);
        FlagSnap held1 = Need(snaps, "held", 1);
        FlagSnap held9 = Need(snaps, "held", 9);
        if (held0.Layer != "Dynamic" || held0.Motion != "Kinematic" || !held0.Pending || held0.Awake || !held0.Selected)
            throw new InvalidOperationException("selected box was not held kinematic");
        if (held1.Pending || held1.Awake || !Same(held0.Pos, held9.Pos) || !Same(held9.Vel, Vector3.Zero))
            throw new InvalidOperationException("selected box fell");
    }

    static FlagSnap Need(List<FlagSnap> snaps, string name, int beat)
    {
        foreach (FlagSnap snap in snaps)
            if (snap.Name == name && snap.Beat == beat)
                return snap;
        throw new InvalidOperationException(name + " beat " + beat.ToString(CultureInfo.InvariantCulture) + " is missing");
    }

    static bool Same(Vector3 left, Vector3 right)
        => left.X == right.X && left.Y == right.Y && left.Z == right.Z;

    sealed class FlagSnap
    {
        internal string Name;
        internal int Beat;
        internal uint Local;
        internal bool Physical;
        internal bool Phantom;
        internal bool Volume;
        internal bool Selected;
        internal string Layer;
        internal string Motion;
        internal bool Sensor;
        internal bool Pending;
        internal bool Awake;
        internal bool Subscribed;
        internal bool Wants;
        internal float Score;
        internal int Events;
        internal Vector3 Pos;
        internal Vector3 Vel;

        internal static FlagSnap Read(string name, int beat, PhysicsActor actor, int events)
        {
            object backend = Member(actor, "_backend");
            object body = Member(actor, "_body");
            object table = Member(backend, "_bodies");
            object raw = Member(body, "Value");
            if (raw is not uint handle)
                throw new InvalidOperationException("body handle is not a uint");
            MethodInfo tryGet = table.GetType().GetMethod("TryGet")
                ?? throw new InvalidOperationException("TryGet is missing");
            object[] args = { handle, null };
            if (tryGet.Invoke(table, args) is not bool found || !found || args[1] == null)
                throw new InvalidOperationException(name + " body record is missing");
            object record = args[1];
            MethodInfo awake = backend.GetType().GetMethod("IsBodyAwake")
                ?? throw new InvalidOperationException("IsBodyAwake is missing");
            if (awake.Invoke(backend, new[] { body }) is not bool isAwake)
                throw new InvalidOperationException("IsBodyAwake did not return a bool");
            return new FlagSnap
            {
                Name = name,
                Beat = beat,
                Local = Convert.ToUInt32(Member(actor, "LocalID"), CultureInfo.InvariantCulture),
                Physical = (bool)Member(actor, "_isPhysical"),
                Phantom = (bool)Member(actor, "_isPhantom"),
                Volume = (bool)Member(actor, "_isVolumeDetect"),
                Selected = (bool)Member(actor, "_selected"),
                Layer = Member(record, "Layer").ToString(),
                Motion = Member(record, "MotionType").ToString(),
                Sensor = (bool)Member(actor, "_isVolumeDetect"),
                Pending = (bool)Member(actor, "_activationPending"),
                Awake = isAwake,
                Subscribed = actor.SubscribedEvents(),
                Wants = (bool)Member(record, "WantsContactEvents"),
                Score = actor.CollisionScore,
                Events = events,
                Pos = actor.Position,
                Vel = actor.Velocity,
            };
        }

        internal string Line()
        {
            return string.Join(' ',
                "state", Name,
                "beat", Beat.ToString(CultureInfo.InvariantCulture),
                "local", Local.ToString(CultureInfo.InvariantCulture),
                "physical", Bit(Physical),
                "phantom", Bit(Phantom),
                "volume", Bit(Volume),
                "selected", Bit(Selected),
                "layer", Layer,
                "motion", Motion,
                "sensor", Bit(Sensor),
                "pending", Bit(Pending),
                "awake", Bit(Awake),
                "subscribed", Bit(Subscribed),
                "wants", Bit(Wants),
                "score", F(Score),
                "events", Events.ToString(CultureInfo.InvariantCulture),
                "pos", F(Pos.X), F(Pos.Y), F(Pos.Z),
                "vel", F(Vel.X), F(Vel.Y), F(Vel.Z));
        }

        static string Bit(bool value) => value ? "1" : "0";
    }

    // SetTerrain's invalid-id branch (JoltPhysicsBackend.cs 4573-4582).
    // A full table refuses the first terrain body and a later swap.
    // An open table stores the body and clears the missing flag.
    // Two reads must match. The drop files are already written.
    static string TerrainRefusalText()
    {
        string first = CaptureTerrainRefusal();
        string second = CaptureTerrainRefusal();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("terrain refusal differed between two reads");
        return first;
    }

    static string CaptureTerrainRefusal()
    {
        var text = new StringBuilder();
        text.Append("format 1\n");
        text.Append("source JoltPhysicsBackend.cs 4573-4582\n");
        text.Append("source_scene JoltScene.cs 3585-3590\n");
        AppendTerrainCase(text, "filled", 16, 16);
        AppendTerrainCase(text, "open", 32, 0);
        return text.ToString();
    }

    static void AppendTerrainCase(StringBuilder text, string name, int maxBodies, int fill)
    {
        PhysicsBackendSettings settings = PhysicsBackendSettings.Default;
        settings.CollisionSteps = 6;
        settings.MaxBodies = maxBodies;
        settings.MaxBodyPairs = 65536;
        settings.MaxContactConstraints = 16384;
        var backend = new JoltPhysicsBackend();
        try
        {
            backend.Initialize(settings);
            ShapeId box = backend.CreateBoxShape(new System.Numerics.Vector3(0.5f));
            for (int i = 0; i < fill; i++)
            {
                BodyDesc desc = BodyDesc.Default;
                desc.Shape = box;
                desc.Position = new System.Numerics.Vector3(10f + i * 2f, 10f, 10f);
                if (!backend.CreateBody(desc).IsValid)
                    throw new InvalidOperationException(name + " fill was refused");
            }
            PhysicsCapacityStats before = backend.GetCapacityStats();
            if (before.BodyCreateFailures != 0 || before.TerrainBodyMissing)
                throw new InvalidOperationException(name + " started missing terrain");
            float[] heights = new float[17 * 17];
            ShapeId field = backend.CreateHeightFieldShape(heights, 17, 17, System.Numerics.Vector3.One);
            backend.SetTerrain(field, System.Numerics.Vector3.Zero);
            PhysicsCapacityStats first = backend.GetCapacityStats();
            backend.SetTerrain(field, System.Numerics.Vector3.Zero);
            PhysicsCapacityStats swap = backend.GetCapacityStats();
            text.Append("case ").Append(name).Append('\n');
            LineCount(text, "max_bodies", maxBodies);
            LineCount(text, "filled", fill);
            LineCount(text, "failures_before", before.BodyCreateFailures);
            text.Append("missing_before ").Append(before.TerrainBodyMissing ? "true" : "false").Append('\n');
            LineCount(text, "live_before", before.LiveBodyCount);
            LineCount(text, "failures_first", first.BodyCreateFailures);
            text.Append("missing_first ").Append(first.TerrainBodyMissing ? "true" : "false").Append('\n');
            LineCount(text, "live_first", first.LiveBodyCount);
            LineCount(text, "failures_swap", swap.BodyCreateFailures);
            text.Append("missing_swap ").Append(swap.TerrainBodyMissing ? "true" : "false").Append('\n');
            LineCount(text, "live_swap", swap.LiveBodyCount);
        }
        finally
        {
            backend.Dispose();
        }
    }

    static void LineCount(StringBuilder text, string key, long value)
    {
        text.Append(key).Append(' ').Append(value.ToString(CultureInfo.InvariantCulture)).Append('\n');
    }

    static string SceneRaysText()
    {
        var text = new StringBuilder("format 1\n");
        var diagonal = new System.Numerics.Vector3(1, 2, 3);
        var displacement = diagonal / diagonal.Length() * 10f;
        text.AppendLine($"oblique {F(displacement.X)} {F(displacement.Y)} {F(displacement.Z)}");
        var scenario = new Scenario {
            Name = "scene-rays", DefaultDuration = _ => 2f / 11f,
            World = _ => (Enumerable.Repeat(25f, 256 * 256).ToArray(), 20f),
            Setup = run => {
                foreach (var (z, id) in new[] { (40f, 7101u), (36f, 7102u) })
                    run.Actor = run.AddPart(PrimitiveBaseShape.CreateBox(), new Vector3(1f), new Vector3(64.5f, 64.5f, z), Quaternion.Identity, false, id);
                run.ActorSize = new Vector3(1f);
            },
            Input = run => {
                if (run.Heartbeats != 1) return;
                var backend = (IPhysicsBackend)Member(run.PhysicsScene, "_backend");
                var start = new System.Numerics.Vector3(64.5f, 64.5f, 50f);
                var dir = -System.Numerics.Vector3.UnitZ;
                foreach (int length in new[] { 4, 2, 1 }) {
                    RayHit[] hits = new RayHit[length];
                    int n = backend.RayCastAll(start, dir, 30f, QueryFilter.Terrain | QueryFilter.Static, hits);
                    if (n != Math.Min(length, 3)) throw new InvalidOperationException("unexpected scene ray count " + n);
                    text.AppendLine($"span {length} {n}");
                    foreach (var hit in hits.Take(n))
                        text.AppendLine($"hit {hit.Body.Value} {hit.UserData} {F(hit.Distance)} {F(hit.Point.Z)} {F(hit.Normal.Z)}");
                }
            }
        };
        Harness.Run(scenario, new HarnessOptions { RateHz=11, PhysicsRateHz=0, Duration=2f/11f, WarmUpStep=false });
        return text.ToString().Replace("\r\n", "\n");
    }

    // Mass and one horizontal ray for each analytic shape, on the stock rate-0 harness.
    // Mass is read in Setup, as MassReadoutTests.cs 78-82. The ray is the second input,
    // after one Simulate, through JoltScene.RaycastWorld (JoltScene.cs 2274-2280).
    // A third heartbeat exists so the second post-step pose can be read on the next
    // input, before that heartbeat's Simulate. The compared flight is the first two.
    // Two reads must match. The drop files are written before this and are not changed.
    const float EnvelopeDuration = 2.5f / 11f;
    const int FlightSteps = 2;

    static string EnvelopeText()
    {
        string first = CaptureEnvelope();
        string second = CaptureEnvelope();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("analytic envelope differed between two reads");
        return first;
    }

    static string CaptureEnvelope()
    {
        var specs = new (string Name, bool Physical, uint Local, PrimitiveBaseShape Shape, Vector3 Size, Vector3 Position)[]
        {
            ("box-static", false, 4101, PrimitiveBaseShape.CreateBox(), new Vector3(1f, 1f, 1f), new Vector3(64f, 64f, 45f)),
            ("box-dynamic", true, 4102, PrimitiveBaseShape.CreateBox(), new Vector3(1f, 1f, 1f), new Vector3(80f, 80f, 45f)),
            ("sphere-static", false, 4103, PrimitiveBaseShape.CreateSphere(), new Vector3(2f, 2f, 2f), new Vector3(96f, 96f, 45f)),
            ("sphere-dynamic", true, 4104, PrimitiveBaseShape.CreateSphere(), new Vector3(2f, 2f, 2f), new Vector3(112f, 112f, 45f)),
            ("cylinder-static", false, 4105, CircleStraight(), new Vector3(1f, 1f, 2f), new Vector3(128f, 48f, 45f)),
            ("cylinder-dynamic", true, 4106, CircleStraight(), new Vector3(1f, 1f, 2f), new Vector3(144f, 48f, 45f)),
        };
        var shapes = new List<string>();
        var placed = new List<(string Name, bool Physical, uint Local, PhysicsActor Actor)>();
        var rays = new List<string>();
        var flights = new List<string>();
        float gravityX = float.NaN, gravityY = float.NaN, gravityZ = float.NaN;
        float linearDamping = float.NaN, heartbeat = float.NaN;
        int collisionSteps = -1;
        var scenario = new Scenario
        {
            Name = "analytic-envelope",
            DefaultDuration = _ => EnvelopeDuration,
            Setup = run =>
            {
                object scene = run.PhysicsScene;
                object gravity = Member(scene, "DefaultGravity");
                gravityX = Component(gravity, "X");
                gravityY = Component(gravity, "Y");
                gravityZ = Component(gravity, "Z");
                linearDamping = (float)Member(scene, "PrimLinearDamping");
                collisionSteps = (int)Member(scene, "CollisionSteps");
                heartbeat = (float)run.Dt;
                if (collisionSteps < 1 || !float.IsFinite(gravityZ) || !float.IsFinite(linearDamping) || heartbeat <= 0f)
                    throw new InvalidOperationException("analytic envelope is missing gravity, damping or the solver step");
                foreach (var spec in specs)
                {
                    PhysicsActor actor = run.AddPart(spec.Shape, spec.Size, spec.Position, Quaternion.Identity, spec.Physical, spec.Local);
                    if (spec.Name == "box-static")
                        run.Actor = actor;
                    placed.Add((spec.Name, spec.Physical, spec.Local, actor));
                    shapes.Add(string.Join(' ',
                        "shape", spec.Name,
                        "physical", spec.Physical ? "1" : "0",
                        "local", spec.Local.ToString(CultureInfo.InvariantCulture),
                        "pos", F(actor.Position.X), F(actor.Position.Y), F(actor.Position.Z),
                        "size", F(actor.Size.X), F(actor.Size.Y), F(actor.Size.Z),
                        "mass", F(actor.Mass)));
                }
            },
            Input = run =>
            {
                if (run.Heartbeats >= 1 && run.Heartbeats <= FlightSteps)
                {
                    foreach (var spec in placed)
                    {
                        if (!spec.Physical)
                            continue;
                        Vector3 position = spec.Actor.Position;
                        Vector3 velocity = spec.Actor.Velocity;
                        flights.Add(string.Join(' ',
                            "flight", spec.Name,
                            "step", run.Heartbeats.ToString(CultureInfo.InvariantCulture),
                            "pos", F(position.X), F(position.Y), F(position.Z),
                            "vel", F(velocity.X), F(velocity.Y), F(velocity.Z)));
                    }
                }
                if (run.Heartbeats != 1)
                    return;
                foreach (var spec in placed)
                {
                    if (spec.Physical)
                        continue;
                    Vector3 start = spec.Actor.Position - new Vector3(5f, 0f, 0f);
                    List<ContactResult> hits = run.PhysicsScene.RaycastWorld(start, Vector3.UnitX, 10f, 1);
                    if (hits.Count != 1 || hits[0].ConsumerID != spec.Local)
                        throw new InvalidOperationException(
                            spec.Name + " ray hits " + hits.Count.ToString(CultureInfo.InvariantCulture)
                            + (hits.Count == 0 ? "" : " consumer " + hits[0].ConsumerID.ToString(CultureInfo.InvariantCulture)));
                    ContactResult hit = hits[0];
                    rays.Add(string.Join(' ',
                        "ray", spec.Name,
                        "heartbeats", run.Heartbeats.ToString(CultureInfo.InvariantCulture),
                        "start", F(start.X), F(start.Y), F(start.Z),
                        "dir", F(Vector3.UnitX.X), F(Vector3.UnitX.Y), F(Vector3.UnitX.Z),
                        "length", F(10f),
                        "hits", "1",
                        "consumer", hit.ConsumerID.ToString(CultureInfo.InvariantCulture),
                        "pos", F(hit.Pos.X), F(hit.Pos.Y), F(hit.Pos.Z),
                        "normal", F(hit.Normal.X), F(hit.Normal.Y), F(hit.Normal.Z),
                        "depth", F(hit.Depth)));
                }
            },
        };
        var options = new HarnessOptions { PhysicsRateHz = 0, Duration = EnvelopeDuration };
        RunResult result = Harness.Run(scenario, options);
        if (result.PhysicsRateHz != 0)
            throw new InvalidOperationException("analytic envelope physics rate was " + result.PhysicsRateHz.ToString("R", CultureInfo.InvariantCulture));
        if (result.Samples.Count != 3)
            throw new InvalidOperationException("analytic envelope samples were " + result.Samples.Count.ToString(CultureInfo.InvariantCulture));
        if (shapes.Count != 6 || rays.Count != 3 || flights.Count != FlightSteps * 3)
            throw new InvalidOperationException("analytic envelope recorded " + shapes.Count + " shapes, " + rays.Count + " rays and " + flights.Count + " flights");
        var text = new StringBuilder();
        text.Append("format 1\n");
        text.Append("channel harness\n");
        text.Append("scenario analytic-envelope\n");
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("mass JoltPrim.Mass\n");
        text.Append("mass_source JoltPrim.cs 1228-1236\n");
        text.Append("mass_read MassReadoutTests.cs 78-82\n");
        text.Append("ray JoltScene.RaycastWorld\n");
        text.Append("ray_source JoltScene.cs 2274-2280\n");
        text.Append("extent PhysicsActor.Size\n");
        text.Append("rate_hz 11\n");
        text.Append("physics_rate_hz 0\n");
        text.Append("samples ").Append(result.Samples.Count.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("reads 2\n");
        text.Append("flight_steps ").Append(FlightSteps.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("collision_steps ").Append(collisionSteps.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("gravity ").Append(F(gravityX)).Append(' ').Append(F(gravityY)).Append(' ').Append(F(gravityZ)).Append('\n');
        text.Append("linear_damping ").Append(F(linearDamping)).Append('\n');
        text.Append("heartbeat ").Append(F(heartbeat)).Append('\n');
        text.Append("position_tolerance_m 0.001\n");
        text.Append("velocity_tolerance_m_s 0.01\n");
        text.Append("mass_decimals 3\n");
        text.Append('\n');
        foreach (string line in shapes)
            text.Append(line).Append('\n');
        foreach (string line in rays)
            text.Append(line).Append('\n');
        foreach (string line in flights)
            text.Append(line).Append('\n');
        return text.ToString();
    }

    static object Member(object target, string name)
    {
        const BindingFlags flags = BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic;
        Type type = target.GetType();
        PropertyInfo property = type.GetProperty(name, flags);
        if (property != null)
            return property.GetValue(target) ?? throw new InvalidOperationException(name + " is null");
        FieldInfo field = type.GetField(name, flags) ?? throw new InvalidOperationException(name + " is missing");
        return field.GetValue(target) ?? throw new InvalidOperationException(name + " is null");
    }

    static float Component(object vector, string name)
    {
        object value = Member(vector, name);
        return value is float number ? number : throw new InvalidOperationException(name + " is not a float");
    }

    static PrimitiveBaseShape CircleStraight()
    {
        PrimitiveBaseShape shape = PrimitiveBaseShape.CreateBox();
        shape.ProfileShape = ProfileShape.Circle;
        shape.PathCurve = (byte)Extrusion.Straight;
        return shape;
    }

    static Captured Capture(string revision) => Capture(revision, 0);

    static Captured Capture(string revision, double physicsRateHz)
    {
        NativeIdentity native = RequireAnchor();
        string cacheDir = Path.Combine(Path.GetTempPath(), "harness-sculpt-cache");
        if (Directory.Exists(cacheDir))
            Directory.Delete(cacheDir, true);
        var host = new Host();
        host.NoteFilesBefore(CacheFiles(cacheDir).Count);
        Scenario source = Harness.Find(ScenarioName);
        var scenario = new Scenario
        {
            Name = source.Name,
            Description = source.Description,
            Slopes = source.Slopes,
            UsesSlope = source.UsesSlope,
            DefaultDuration = source.DefaultDuration,
            DefaultHold = source.DefaultHold,
            World = source.World,
            Setup = host.Setup(source.Setup),
            Input = host.Input(source.Input),
            Steady = source.Steady,
            SteadyFromPath = source.SteadyFromPath,
            Gap = source.Gap,
            PassedThrough = source.PassedThrough,
            UsesShot = source.UsesShot,
            AllowsTerrainFile = source.AllowsTerrainFile,
        };
        var options = new HarnessOptions();
        if (physicsRateHz > 0)
            options.PhysicsRateHz = physicsRateHz;
        RunResult result = Harness.Run(scenario, options);
        host.Finish(result, physicsRateHz);
        ConfirmLoaded(native);
        int cacheAfter = CacheFiles(cacheDir).Count;
        string cacheHash = HashBytes(CacheBytes(cacheDir));
        if (Directory.Exists(cacheDir))
            Directory.Delete(cacheDir, true);
        return host.ToCaptured(result, revision, native, cacheAfter, cacheHash);
    }

    static NativeIdentity RequireAnchor()
    {
        string rid = JoltNative.CurrentRid();
        if (!string.Equals(rid, AnchorRid, StringComparison.Ordinal))
            throw new NativeSkip("this process is " + rid + "; the anchor is " + AnchorRid);
        JoltNativeInfo info;
        try
        {
            info = JoltNative.Check(JoltNative.DefaultBaseDirectory(), rid, false);
        }
        catch (JoltNativeException exception)
        {
            throw new NativeSkip(exception.Message);
        }
        var file = new FileInfo(info.Path);
        if (!string.Equals(file.Name, AnchorFile, StringComparison.Ordinal)
            || file.Length != AnchorBytes
            || !string.Equals(info.Sha256, AnchorSha, StringComparison.OrdinalIgnoreCase))
        {
            throw new NativeSkip(
                file.Name + " is " + file.Length + " bytes sha256 " + info.Sha256
                + "; the anchor is " + AnchorFile + " " + AnchorBytes + " bytes sha256 " + AnchorSha);
        }
        if (info.Build == null || info.Build.Origin != AnchorOrigin)
            throw new NativeSkip("the anchor's record is not the " + AnchorOrigin + " build");
        string key = BaselineCheck.KeyFor(info.Build);
        if (!string.Equals(key, Baseline, StringComparison.Ordinal))
            throw new NativeSkip("the anchor's baseline is " + (key ?? "none") + ", not " + Baseline);
        return new NativeIdentity(file.Name, file.Length, info.Sha256, info.Rid, info.Build.Origin.ToString());
    }

    static void ConfirmLoaded(NativeIdentity native)
    {
        object loaded = typeof(JoltNative).GetField("s_loaded", Stat).GetValue(null);
        if (loaded == null)
            throw new InvalidOperationException("Harness.Run did not load joltc");
        string sha = (string)loaded.GetType().GetProperty("Sha256").GetValue(loaded);
        string rid = (string)loaded.GetType().GetProperty("Rid").GetValue(loaded);
        string path = (string)loaded.GetType().GetProperty("Path").GetValue(loaded);
        if (!string.Equals(sha, native.Sha256, StringComparison.OrdinalIgnoreCase)
            || !string.Equals(rid, native.Rid, StringComparison.Ordinal)
            || !string.Equals(Path.GetFileName(path), native.File, StringComparison.Ordinal))
            throw new NativeSkip("the loaded native is not the anchor that was checked");
    }

    static Dictionary<string, string> Encode(Captured captured)
    {
        string samples = SamplesText(captured);
        string events = EventsText(captured);
        string providers = ProvidersText(captured);
        string clock = ClockText(captured);
        string config = captured.Config;
        string materials = captured.Materials;
        string assets = AssetsText();
        string cache = CacheText(captured);
        var files = new Dictionary<string, string>(StringComparer.Ordinal)
        {
            ["samples.txt"] = samples,
            ["events.txt"] = events,
            ["providers.txt"] = providers,
            ["clock.txt"] = clock,
            ["config.txt"] = config,
            ["materials.txt"] = materials,
            ["assets.txt"] = assets,
            ["cache.txt"] = cache,
        };
        files["provenance.txt"] = ProvenanceText(captured, files);
        files["negative-clock.txt"] = MutateFirstNumber(clock, "input_ticks=", 1);
        files["negative-collider.txt"] = MutateFirstNumber(events, "collider=", 1);
        if (files["negative-clock.txt"] == clock)
            throw new InvalidOperationException("wrong-clock negative did not change the clock");
        if (files["negative-collider.txt"] == events)
            throw new InvalidOperationException("wrong-collider negative did not change a collider");
        return files;
    }

    static string SamplesText(Captured captured)
    {
        var text = new StringBuilder();
        text.Append(FormatLine).Append('\n');
        for (int i = 0; i < captured.Samples.Count; i++)
        {
            Sample sample = captured.Samples[i];
            text.Append("i=").Append(i.ToString(CultureInfo.InvariantCulture));
            text.Append(" steps=").Append(captured.Steps[i].ToString(CultureInfo.InvariantCulture));
            text.Append(" t=").Append(D(sample.T));
            text.Append(" px=").Append(F(sample.Position.X));
            text.Append(" py=").Append(F(sample.Position.Y));
            text.Append(" pz=").Append(F(sample.Position.Z));
            text.Append(" vx=").Append(F(sample.Velocity.X));
            text.Append(" vy=").Append(F(sample.Velocity.Y));
            text.Append(" vz=").Append(F(sample.Velocity.Z));
            text.Append(" wx=").Append(F(sample.AngularVelocity.X));
            text.Append(" wy=").Append(F(sample.AngularVelocity.Y));
            text.Append(" wz=").Append(F(sample.AngularVelocity.Z));
            text.Append(" qx=").Append(F(sample.Rotation.X));
            text.Append(" qy=").Append(F(sample.Rotation.Y));
            text.Append(" qz=").Append(F(sample.Rotation.Z));
            text.Append(" qw=").Append(F(sample.Rotation.W));
            text.Append(" touching=").Append(sample.Touching ? "1" : "0");
            text.Append(" awake_bodies=").Append(sample.Active.ToString(CultureInfo.InvariantCulture));
            text.Append(" awake=").Append(captured.Awake[i] ? "1" : "0");
            text.Append(" ox=").Append(F(sample.Other.X));
            text.Append(" oy=").Append(F(sample.Other.Y));
            text.Append(" oz=").Append(F(sample.Other.Z));
            text.Append(" ovx=").Append(F(sample.OtherVelocity.X));
            text.Append(" ovy=").Append(F(sample.OtherVelocity.Y));
            text.Append(" ovz=").Append(F(sample.OtherVelocity.Z));
            text.Append(" oqx=").Append(F(sample.OtherRotation.X));
            text.Append(" oqy=").Append(F(sample.OtherRotation.Y));
            text.Append(" oqz=").Append(F(sample.OtherRotation.Z));
            text.Append(" oqw=").Append(F(sample.OtherRotation.W));
            text.Append(" tilt=").Append(F(sample.Tilt));
            text.Append(" height=").Append(F(sample.Height));
            text.Append('\n');
        }
        return text.ToString();
    }

    static string EventsText(Captured captured)
    {
        var text = new StringBuilder();
        text.Append(FormatLine).Append('\n');
        foreach (string line in captured.Events)
            text.Append(line).Append('\n');
        foreach (string line in captured.Phases)
            text.Append(line).Append('\n');
        return text.ToString();
    }

    static string ProvidersText(Captured captured)
    {
        var text = new StringBuilder();
        text.Append(FormatLine).Append('\n');
        text.Append("seam RecordingStepForceProvider\n");
        text.Append("stock_attached ").Append(captured.StockProviders.ToString(CultureInfo.InvariantCulture)).Append('\n');
        foreach (string name in captured.ProviderNames)
            text.Append("provider ").Append(name).Append('\n');
        return text.ToString();
    }

    static string ClockText(Captured captured)
    {
        var text = new StringBuilder();
        text.Append(FormatLine).Append('\n');
        for (int i = 0; i < captured.InputTicks.Count; i++)
        {
            text.Append("i=").Append(i.ToString(CultureInfo.InvariantCulture));
            text.Append(" input_ticks=").Append(captured.InputTicks[i].ToString(CultureInfo.InvariantCulture));
            text.Append(" step_ticks=");
            text.Append(captured.StepTicks[i] is long ticks
                ? ticks.ToString(CultureInfo.InvariantCulture)
                : "unobserved");
            text.Append('\n');
        }
        return text.ToString();
    }

    static string AssetsText()
    {
        var text = new StringBuilder();
        text.Append(FormatLine).Append('\n');
        text.Append("bytes 0\n");
        text.Append("sha256 ").Append(HashBytes(Array.Empty<byte>())).Append('\n');
        text.Append("kind analytic-box\n");
        return text.ToString();
    }

    static string CacheText(Captured captured)
    {
        var text = new StringBuilder();
        text.Append(FormatLine).Append('\n');
        text.Append("cold ").Append(captured.FilesBefore == 0 ? "true" : "false").Append('\n');
        text.Append("files_before ").Append(captured.FilesBefore.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("files_after ").Append(captured.CacheFiles.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("content_sha256 ").Append(captured.CacheHash).Append('\n');
        return text.ToString();
    }

    static string ProvenanceText(Captured captured, Dictionary<string, string> files)
    {
        var text = new StringBuilder();
        text.Append(FormatLine).Append('\n');
        text.Append("scenario ").Append(ScenarioName).Append('\n');
        text.Append("revision ").Append(captured.Revision).Append('\n');
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("heartbeat 1/11\n");
        text.Append("rate_hz ").Append(captured.RateHz.ToString("R", CultureInfo.InvariantCulture)).Append('\n');
        text.Append("physics_rate_hz ").Append(captured.PhysicsRateHz.ToString("R", CultureInfo.InvariantCulture)).Append('\n');
        text.Append("substepping ").Append(captured.Substepping ? "true" : "false").Append('\n');
        text.Append("step_source ").Append(captured.Substepping ? "substeps" : "one_step").Append('\n');
        text.Append("warmup_steps ").Append(captured.WarmupSteps.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("subscribe_ms ").Append(SubscribeMs.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("native_file ").Append(captured.Native.File).Append('\n');
        text.Append("native_size ").Append(captured.Native.Bytes.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("native_sha256 ").Append(captured.Native.Sha256).Append('\n');
        text.Append("native_rid ").Append(captured.Native.Rid).Append('\n');
        text.Append("native_origin ").Append(captured.Native.Origin).Append('\n');
        text.Append("package ").Append(JoltNative.PackageId).Append('\n');
        text.Append("package_version ").Append(JoltNative.PackageVersion).Append('\n');
        text.Append("harness_commit ").Append(captured.Revision).Append('\n');
        text.Append("first_heartbeat ").Append(captured.FirstHeartbeat.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("first_t ").Append(D(captured.Samples[0].T)).Append('\n');
        text.Append("samples ").Append(captured.Samples.Count.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("events ").Append(captured.Events.Count.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("phases ").Append(captured.Phases.Count.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("provider_calls ").Append(captured.ProviderCalls.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("stock_providers ").Append(captured.StockProviders.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("seam_calls ").Append(captured.SeamCalls.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("seam_forwarded ").Append(captured.SeamForwarded.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("dt_f64 ").Append(D(captured.Dt)).Append('\n');
        text.Append("simulate_dt_f32 ").Append(F(captured.SimulateDt)).Append('\n');
        text.Append("effective_step_rate ").Append(F(captured.EffectiveRate)).Append('\n');
        text.Append("effective_warning ").Append(captured.EffectiveWarning ?? "none").Append('\n');
        text.Append("effective_note ").Append(captured.EffectiveNote ?? "none").Append('\n');
        text.Append("body_local ").Append(captured.BodyLocal.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("body_handle ").Append(captured.BodyHandle.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("material_pins ").Append(captured.MaterialPins ? "true" : "false").Append('\n');
        text.Append("use_defaults ").Append(captured.UseDefaults ? "true" : "false").Append('\n');
        text.Append("shipped_config ").Append(captured.ShippedConfig ? "true" : "false").Append('\n');
        text.Append("warm_up ").Append(captured.WarmUp ? "true" : "false").Append('\n');
        text.Append("simulator_prims ").Append(captured.SimulatorPrims ? "true" : "false").Append('\n');
        text.Append("region_mesher ").Append(captured.RegionMesher ? "true" : "false").Append('\n');
        text.Append("presets_before_setup ").Append(captured.PresetsBeforeSetup).Append('\n');
        foreach (string name in new[] { "samples", "events", "providers", "clock", "config", "materials", "assets", "cache" })
        {
            text.Append("channel ").Append(name).Append(' ');
            text.Append(HashText(files[name + ".txt"])).Append('\n');
        }
        text.Append("negative clock\n");
        text.Append("negative collider\n");
        return text.ToString();
    }

    static string MutateFirstNumber(string text, string key, long delta)
    {
        int at = text.IndexOf(key, StringComparison.Ordinal);
        if (at < 0)
            throw new InvalidOperationException("no " + key + " to mutate");
        int start = at + key.Length;
        int end = start;
        while (end < text.Length && text[end] >= '0' && text[end] <= '9')
            end++;
        if (end == start)
            throw new InvalidOperationException(key + " is not a number");
        long value = long.Parse(text[start..end], CultureInfo.InvariantCulture) + delta;
        return text[..start] + value.ToString(CultureInfo.InvariantCulture) + text[end..];
    }

    static void RejectMachinePaths(string text, string reference)
    {
        if (text.Contains(reference, StringComparison.Ordinal) || text.Contains("/home/", StringComparison.Ordinal)
            || text.Contains("\\Users\\", StringComparison.Ordinal) || text.Contains("/mnt/", StringComparison.Ordinal)
            || text.Contains("/tmp/", StringComparison.Ordinal))
            throw new InvalidOperationException("recording contains a machine path");
    }

    static void CompareTrees(string scratch, string directory)
    {
        var expected = new HashSet<string>(Directory.EnumerateFiles(directory, "*", SearchOption.AllDirectories)
            .Select(path => Path.GetRelativePath(directory, path)));
        var actual = new HashSet<string>(Directory.EnumerateFiles(scratch, "*", SearchOption.AllDirectories)
            .Select(path => Path.GetRelativePath(scratch, path)));
        if (!expected.SetEquals(actual))
            throw new InvalidOperationException("fixture files differ");
        foreach (string relative in expected.OrderBy(path => path, StringComparer.Ordinal))
        {
            string left = File.ReadAllText(Path.Combine(scratch, relative));
            string right = File.ReadAllText(Path.Combine(directory, relative));
            if (left != right)
                throw new InvalidOperationException(relative + " changed");
        }
    }

    static string F(float value) => BitConverter.SingleToInt32Bits(value).ToString("X8");
    static string D(double value) => BitConverter.DoubleToInt64Bits(value).ToString("X16");

    static string HashText(string text) => HashBytes(Encoding.UTF8.GetBytes(text));

    static string HashBytes(byte[] bytes)
    {
        return Convert.ToHexString(SHA256.HashData(bytes));
    }

    static List<string> CacheFiles(string cacheDir)
    {
        if (!Directory.Exists(cacheDir))
            return new List<string>();
        return Directory.EnumerateFiles(cacheDir, "*", SearchOption.AllDirectories)
            .Select(path => Path.GetRelativePath(cacheDir, path))
            .OrderBy(path => path, StringComparer.Ordinal)
            .ToList();
    }

    static byte[] CacheBytes(string cacheDir)
    {
        var buffer = new MemoryStream();
        foreach (string relative in CacheFiles(cacheDir))
        {
            byte[] name = Encoding.UTF8.GetBytes(relative + "\n");
            buffer.Write(name);
            byte[] body = File.ReadAllBytes(Path.Combine(cacheDir, relative));
            buffer.Write(body);
        }
        return buffer.ToArray();
    }

    sealed class Host
    {
        readonly List<long> _marks = new();
        readonly List<long?> _substepMarks = new();
        readonly List<long> _inputTicks = new();
        readonly List<long?> _stepTicks = new();
        readonly List<string> _events = new();
        readonly HashSet<uint> _touching = new();
        bool _land;
        int _heartbeat = -1;
        long _warmupSteps;
        bool _substepping;
        int _stockProviders;
        readonly List<string> _providerNames = new();
        uint _bodyLocal;
        uint _bodyHandle;
        string _materials = "";
        string _config = "";
        float _effectiveRate;
        string _effectiveWarning;
        string _effectiveNote;
        double _dt;
        float _simulateDt;
        int _seamCalls;
        int _seamForwarded;
        int _providerCalls;
        int _filesBefore;
        int _firstHeartbeat;
        bool _sawHeartbeat;
        bool _materialPins;
        bool _useDefaults;
        bool _shippedConfig;
        bool _warmUp;
        bool _simulatorPrims;
        bool _regionMesher;
        string _mesherType = "";
        string _presetsBeforeSetup = "";
        readonly List<bool> _awake = new();

        internal void NoteFilesBefore(int count) => _filesBefore = count;
        Func<DateTime> _clock;
        readonly List<string> _phases = new();
        CollisionWatch _watch;
        bool _subscribed;
        PhysicsActor _actor;

        internal Action<Run> Setup(Action<Run> source) => run =>
        {
            HarnessOptions options = run.Options;
            _presetsBeforeSetup = options.VehicleRoute == VehicleRoute.None
                && options.VehicleParams.Count == 0
                && options.VehicleFlags.Count == 0
                ? "empty_scene"
                : options.VehicleRoute.ToString();
            _useDefaults = options.UseDefaults;
            _shippedConfig = options.ShippedConfig;
            _warmUp = options.WarmUpStep;
            _simulatorPrims = options.SimulatorPrims;
            _materialPins = MaterialPins.Enabled;
            JoltScene scene = Scene(run);
            _warmupSteps = StepCount(scene);
            _substepping = IsSubstepping(scene);
            source(run);
            _actor = run.Actor ?? throw new InvalidOperationException("drop created no actor");
            _bodyLocal = _actor.LocalID;
            _bodyHandle = BodyHandle(_actor);
            _clock = (Func<DateTime>)typeof(JoltScene).GetField("VehicleClock", Inst).GetValue(scene);
            if (_clock == null)
                throw new InvalidOperationException("the harness set no vehicle clock");
            _watch = new CollisionWatch(ScenarioName);
            _watch.Attach(_actor, run);
            _actor.SubscribeEvents(SubscribeMs);
            _actor.OnCollisionUpdate += OnUpdate;
            _subscribed = true;
            run.Watches.Add(_watch);
            _stockProviders = ProviderCount(Backend(_actor));
            _providerNames.AddRange(ProviderNames(Backend(_actor)));
            _materials = Materials(_actor);
            _config = ConfigText(scene);
            _regionMesher = run.Mesher != null;
            _mesherType = run.Mesher == null ? "" : run.Mesher.GetType().FullName ?? "";
            (_effectiveRate, _effectiveWarning, _effectiveNote) = Effective(scene, (float)run.Dt);
            _dt = run.Dt;
            run.Cleanups.Add(() => OnCleanup(run));
        };

        internal Action<Run> Input(Action<Run> source) => run =>
        {
            // The previous heartbeat's step has already been read. The next
            // input has not moved the body yet, so this is that sample's awake flag.
            if (_sawHeartbeat)
                _awake.Add(BodyAwake());
            source?.Invoke(run);
            _heartbeat++;
            if (!_sawHeartbeat)
            {
                _firstHeartbeat = _heartbeat;
                _sawHeartbeat = true;
            }
            JoltScene scene = Scene(run);
            _marks.Add(StepCount(scene));
            _substepMarks.Add(SubstepTotal(scene));
            _inputTicks.Add(_clock().Ticks);
            _stepTicks.Add(null);
        };

        internal void Finish(RunResult result, double expectedPhysicsRate)
        {
            if (result.Samples.Count == 0)
                throw new InvalidOperationException("drop produced no samples");
            if (result.Samples.Count != _inputTicks.Count || _marks.Count != result.Samples.Count + 1)
                throw new InvalidOperationException("samples and heartbeats differ");
            if (_events.Count == 0)
                throw new InvalidOperationException("drop produced no collision event");
            if (!_events.Any(line => line.Contains("collider=0 ", StringComparison.Ordinal)))
                throw new InvalidOperationException("drop produced no terrain collider");
            if (Math.Abs(result.RateHz - 11.0) > 0.0)
                throw new InvalidOperationException("drop heartbeat was not 11 Hz");
            if (result.PhysicsRateHz != expectedPhysicsRate)
            {
                if (expectedPhysicsRate == 0.0)
                    throw new InvalidOperationException("drop physics rate was not 0");
                throw new InvalidOperationException(
                    "drop physics rate was " + result.PhysicsRateHz.ToString("R", CultureInfo.InvariantCulture)
                    + ", not " + expectedPhysicsRate.ToString("R", CultureInfo.InvariantCulture));
            }
            if (_awake.Count != result.Samples.Count)
                throw new InvalidOperationException("awake flags and samples differ");
        }

        void OnCleanup(Run run)
        {
            _awake.Add(BodyAwake());
            foreach ((double t, string ev, uint id) in _watch.Log)
                _phases.Add("phase t=" + D(t) + " event=" + ev.Replace(' ', '-') + " id=" + id.ToString(CultureInfo.InvariantCulture));
            JoltScene scene = Scene(run);
            long end = StepCount(scene);
            long? substepEnd = SubstepTotal(scene);
            _simulateDt = (float)typeof(JoltScene).GetField("LastTimeStep", Inst).GetValue(scene);
            _marks.Add(end);
            _substepMarks.Add(substepEnd);
            if (_subscribed)
                _actor.OnCollisionUpdate -= OnUpdate;
            ProveSeam(scene, _actor);
        }

        void OnUpdate(EventArgs args)
        {
            var update = (CollisionEventUpdate)args;
            long ticks = _clock().Ticks;
            if (_stepTicks[_heartbeat] is long seen && seen != ticks)
                throw new InvalidOperationException("the step clock changed during one heartbeat");
            _stepTicks[_heartbeat] = ticks;
            var ids = new List<uint>(update.m_objCollisionList.Keys);
            ids.Sort();
            var now = new HashSet<uint>(ids);
            bool land = now.Remove(0);
            foreach (uint id in now)
            {
                if (_touching.Add(id))
                    _events.Add(EventLine("start", id, update));
            }
            foreach (uint id in _touching.Where(id => id != 0 && !now.Contains(id)).ToArray())
            {
                _touching.Remove(id);
                _events.Add(EventLine("end", id, update));
            }
            if (land)
            {
                _events.Add(EventLine(_land ? "land" : "land-start", 0, update));
                _land = true;
            }
            else if (_land)
            {
                _events.Add(PhaseOnly("land-end", 0));
                _land = false;
            }
        }

        string EventLine(string phase, uint collider, CollisionEventUpdate update)
        {
            ContactPoint contact = default;
            bool have = update.m_objCollisionList != null && update.m_objCollisionList.TryGetValue(collider, out contact);
            var text = new StringBuilder();
            text.Append("raw i=").Append(_heartbeat.ToString(CultureInfo.InvariantCulture));
            text.Append(" actor=").Append(_bodyLocal.ToString(CultureInfo.InvariantCulture));
            text.Append(" throttle=").Append(_actor.ThrottleUpdates ? "1" : "0");
            text.Append(" previous=").Append(update.CollisionsOnPreviousFrame ? "1" : "0");
            text.Append(" phase=").Append(phase);
            text.Append(" collider=").Append(collider.ToString(CultureInfo.InvariantCulture));
            if (!have)
                contact = default;
            text.Append(" px=").Append(F(contact.Position.X));
            text.Append(" py=").Append(F(contact.Position.Y));
            text.Append(" pz=").Append(F(contact.Position.Z));
            text.Append(" nx=").Append(F(contact.SurfaceNormal.X));
            text.Append(" ny=").Append(F(contact.SurfaceNormal.Y));
            text.Append(" nz=").Append(F(contact.SurfaceNormal.Z));
            text.Append(" pen=").Append(F(contact.PenetrationDepth));
            text.Append(" speed=").Append(F(contact.RelativeSpeed));
            text.Append(" feet=").Append(contact.CharacterFeet ? "1" : "0");
            return text.ToString();
        }

        string PhaseOnly(string phase, uint collider)
        {
            return "raw i=" + _heartbeat.ToString(CultureInfo.InvariantCulture)
                + " actor=" + _bodyLocal.ToString(CultureInfo.InvariantCulture)
                + " throttle=" + (_actor.ThrottleUpdates ? "1" : "0")
                + " previous=0 phase=" + phase
                + " collider=" + collider.ToString(CultureInfo.InvariantCulture)
                + " px=" + F(0f) + " py=" + F(0f) + " pz=" + F(0f)
                + " nx=" + F(0f) + " ny=" + F(0f) + " nz=" + F(0f)
                + " pen=" + F(0f) + " speed=" + F(0f) + " feet=0";
        }

        internal Captured ToCaptured(RunResult result, string revision, NativeIdentity native, int cacheFiles, string cacheHash)
        {
            var steps = new List<long>();
            for (int i = 0; i < result.Samples.Count; i++)
            {
                long count = _substepping
                    ? _substepMarks[i + 1].Value - _substepMarks[i].Value
                    : _marks[i + 1] - _marks[i];
                if (count <= 0)
                    throw new InvalidOperationException("heartbeat " + i + " took no step");
                steps.Add(count);
            }
            return new Captured
            {
                Revision = revision,
                Native = native,
                Samples = result.Samples,
                Steps = steps,
                Events = _events,
                Phases = _phases,
                InputTicks = _inputTicks,
                StepTicks = _stepTicks,
                StockProviders = _stockProviders,
                ProviderNames = _providerNames,
                RateHz = result.RateHz,
                PhysicsRateHz = result.PhysicsRateHz,
                Substepping = _substepping,
                WarmupSteps = _substepping ? _substepMarks[0].Value : _warmupSteps,
                BodyLocal = _bodyLocal,
                BodyHandle = _bodyHandle,
                Materials = _materials,
                Config = _config,
                EffectiveRate = _effectiveRate,
                EffectiveWarning = _effectiveWarning,
                EffectiveNote = _effectiveNote,
                Dt = _dt,
                SimulateDt = _simulateDt,
                SeamCalls = _seamCalls,
                SeamForwarded = _seamForwarded,
                ProviderCalls = _providerCalls,
                Awake = _awake,
                FilesBefore = _filesBefore,
                FirstHeartbeat = _firstHeartbeat,
                MaterialPins = _materialPins,
                UseDefaults = _useDefaults,
                ShippedConfig = _shippedConfig,
                WarmUp = _warmUp,
                SimulatorPrims = _simulatorPrims,
                RegionMesher = _regionMesher,
                MesherType = _mesherType,
                PresetsBeforeSetup = _presetsBeforeSetup,
                CacheFiles = cacheFiles,
                CacheHash = cacheHash,
            };
        }

        bool BodyAwake()
        {
            object backend = Backend(_actor);
            object body = _actor.GetType().GetField("_body", Inst).GetValue(_actor);
            return (bool)backend.GetType().GetMethod("IsBodyAwake").Invoke(backend, new object[] { body });
        }

        void ProveSeam(JoltScene scene, PhysicsActor actor)
        {
            // AttachStepForceProvider's disposable removes its own entry by reference
            // (JoltPhysicsBackend.StepProviders.cs). Replacing the entry leaves that
            // disposable holding an object the list no longer contains. The proof
            // therefore keeps the entry and swaps its Provider field.
            object backend = Backend(actor);
            BodyId body = (BodyId)actor.GetType().GetField("_body", Inst).GetValue(actor);
            object stock = CreateStockProvider(actor, backend);
            if (!(bool)stock.GetType().GetMethod("Arm", Inst).Invoke(stock, new object[]
            {
                body,
                new System.Numerics.Vector3(1f, 0f, 0f),
                System.Numerics.Vector3.Zero,
                1e6f,
                0f,
            }))
                throw new InvalidOperationException("the stock provider did not attach");
            if (ProviderCount(backend) != 1)
                throw new InvalidOperationException("the stock provider did not attach one entry");
            object entry = LastEntry(backend);
            FieldInfo providerField = entry.GetType().GetField("Provider");
            var original = (IStepForceProvider)providerField.GetValue(entry);
            if (!ReferenceEquals(original, stock))
                throw new InvalidOperationException("the attached provider was not the stock provider");
            var wrapper = new RecordingStepForceProvider
            {
                Inner = original,
                OnStock = () => Interlocked.Increment(ref _providerCalls),
            };
            providerField.SetValue(entry, wrapper);
            // OnStep reads the provider list with Volatile.Read. The fence pairs with that acquire.
            Thread.MemoryBarrier();
            if (!ReferenceEquals(LastEntry(backend), entry))
                throw new InvalidOperationException("the seam replaced the provider entry");
            try
            {
                backend.GetType().GetMethod("ActivateBody").Invoke(backend, new object[] { body });
                scene.Simulate((float)_dt);
                if ((bool)stock.GetType().GetProperty("Armed", Inst).GetValue(stock))
                    throw new InvalidOperationException("the stock provider was not stepped");
                if (wrapper.Calls <= 0 || wrapper.Forwarded != wrapper.Calls)
                    throw new InvalidOperationException("the recording seam did not forward a provider call");
                long faults = (long)backend.GetType().GetProperty("StepForceProviderFaults").GetValue(backend);
                if (faults != 0)
                    throw new InvalidOperationException("the stock provider threw");
                _seamCalls = wrapper.Calls;
                _seamForwarded = wrapper.Forwarded;
            }
            finally
            {
                providerField.SetValue(entry, original);
                Thread.MemoryBarrier();
                stock.GetType().GetMethod("Detach", Inst).Invoke(stock, null);
            }
            if (ProviderCount(backend) != 0)
                throw new InvalidOperationException("detach left a step provider");
            if ((bool)backend.GetType().GetProperty("HasStepListener", Inst).GetValue(backend))
                throw new InvalidOperationException("detach left the step listener");
        }

        static object CreateStockProvider(PhysicsActor actor, object backend)
        {
            Type stockType = typeof(JoltScene).Assembly.GetType(
                "OpenSim.Region.PhysicsModules.Jolt.ScriptForceStepProvider", true);
            object stock = Activator.CreateInstance(
                stockType,
                BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic,
                null,
                new object[] { actor, backend },
                null);
            if (stock == null)
                throw new InvalidOperationException("the stock provider was not constructed");
            return stock;
        }

        static object LastEntry(object backend)
        {
            Array list = (Array)backend.GetType().GetField("_stepProviders", Inst).GetValue(backend);
            if (list == null || list.Length == 0)
                throw new InvalidOperationException("the seam proof attached no provider");
            return list.GetValue(list.Length - 1);
        }

        static JoltScene Scene(Run run) => (JoltScene)typeof(Run).GetField("Scene", Inst).GetValue(run);

        static long StepCount(JoltScene scene) => (long)typeof(JoltScene).GetProperty("StepCount", Inst).GetValue(scene);

        static bool IsSubstepping(JoltScene scene) => (bool)typeof(JoltScene).GetProperty("Substepping", Inst).GetValue(scene);

        static long? SubstepTotal(JoltScene scene)
        {
            object substeps = typeof(JoltScene).GetProperty("Substeps", Inst).GetValue(scene);
            if (substeps == null)
                return null;
            return (long)substeps.GetType().GetProperty("Steps", Inst).GetValue(substeps);
        }

        static object Backend(PhysicsActor actor) => actor.GetType().GetField("_backend", Inst).GetValue(actor);

        static uint BodyHandle(PhysicsActor actor)
        {
            object handle = actor.GetType().GetProperty("BodyHandle", Inst).GetValue(actor);
            return (uint)handle.GetType().GetField("Value").GetValue(handle);
        }

        static int ProviderCount(object backend)
        {
            Array list = (Array)backend.GetType().GetField("_stepProviders", Inst).GetValue(backend);
            return list.Length;
        }

        static IEnumerable<string> ProviderNames(object backend)
        {
            Array list = (Array)backend.GetType().GetField("_stepProviders", Inst).GetValue(backend);
            for (int i = 0; i < list.Length; i++)
            {
                object entry = list.GetValue(i);
                object provider = entry.GetType().GetField("Provider").GetValue(entry);
                yield return provider.GetType().Name;
            }
        }

        static string Materials(PhysicsActor actor)
        {
            var text = new StringBuilder();
            text.Append(FormatLine).Append('\n');
            text.Append("friction ").Append(F(actor.Friction)).Append('\n');
            text.Append("restitution ").Append(F(actor.Restitution)).Append('\n');
            text.Append("density ").Append(F(actor.Density)).Append('\n');
            text.Append("gravity ").Append(F(actor.GravModifier)).Append('\n');
            text.Append("buoyancy ").Append(F(actor.Buoyancy)).Append('\n');
            return text.ToString();
        }

        static string ConfigText(JoltScene scene)
        {
            object config = typeof(JoltScene).GetField("_joltConfig", Inst).GetValue(scene);
            var text = new StringBuilder();
            text.Append(FormatLine).Append('\n');
            foreach (FieldInfo field in config.GetType().GetFields(Inst).OrderBy(item => item.Name, StringComparer.Ordinal))
            {
                if (field.IsStatic || !field.IsPublic)
                    continue;
                text.Append(field.Name).Append(' ').Append(FieldText(field.GetValue(config))).Append('\n');
            }
            return text.ToString();
        }

        static (float rate, string warning, string note) Effective(JoltScene scene, float heartbeat)
        {
            object config = typeof(JoltScene).GetField("_joltConfig", Inst).GetValue(scene);
            MethodInfo method = config.GetType().GetMethod("EffectivePhysicsStepRate", Inst);
            object[] args = { heartbeat, null, null };
            object rate = method.Invoke(config, args);
            return ((float)rate, (string)args[1], (string)args[2]);
        }

        static string FieldText(object value)
        {
            if (value == null)
                return "null";
            return value switch
            {
                bool bit => bit ? "true" : "false",
                float number => F(number),
                double number => D(number),
                int number => number.ToString(CultureInfo.InvariantCulture),
                long number => number.ToString(CultureInfo.InvariantCulture),
                Enum name => name.ToString(),
                string text => text,
                _ => throw new InvalidOperationException("unexpected config field " + value.GetType().FullName),
            };
        }
    }
}

/// <summary>
/// Records one provider call and forwards it. OnStep does not allocate.
/// The drop attaches none. The proof attaches <c>ScriptForceStepProvider</c> after the
/// samples are stored and forwards one simulate to that stock provider.
/// </summary>
sealed class RecordingStepForceProvider : IStepForceProvider
{
    internal IStepForceProvider Inner;
    internal int Calls;
    internal int Forwarded;
    internal Action OnStock;

    public void OnStep(in StepBody body, in StepInfo step)
    {
        Interlocked.Increment(ref Calls);
        if (Inner == null)
            return;
        Inner.OnStep(in body, in step);
        Interlocked.Increment(ref Forwarded);
        if (Inner is not RecordingStepForceProvider)
            OnStock?.Invoke();
    }
}

sealed class Captured
{
    internal string Revision;
    internal NativeIdentity Native;
    internal List<Sample> Samples;
    internal List<long> Steps;
    internal List<string> Events;
    internal List<string> Phases;
    internal List<long> InputTicks;
    internal List<long?> StepTicks;
    internal int StockProviders;
    internal List<string> ProviderNames;
    internal double RateHz;
    internal double PhysicsRateHz;
    internal bool Substepping;
    internal long WarmupSteps;
    internal uint BodyLocal;
    internal uint BodyHandle;
    internal string Materials;
    internal string Config;
    internal float EffectiveRate;
    internal string EffectiveWarning;
    internal string EffectiveNote;
    internal double Dt;
    internal float SimulateDt;
    internal int SeamCalls;
    internal int SeamForwarded;
    internal int ProviderCalls;
    internal List<bool> Awake;
    internal int FilesBefore;
    internal int FirstHeartbeat;
    internal bool MaterialPins;
    internal bool UseDefaults;
    internal bool ShippedConfig;
    internal bool WarmUp;
    internal bool SimulatorPrims;
    internal bool RegionMesher;
    internal string MesherType;
    internal string PresetsBeforeSetup;
    internal int CacheFiles;
    internal string CacheHash;
}

readonly record struct NativeIdentity(string File, long Bytes, string Sha256, string Rid, string Origin);
