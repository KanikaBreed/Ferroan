// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The live terrain field swap and the water value as its own input (Q114, P3.2e).
// The box is the rest-ground box (ContactScenarios.cs 68-81 and 103-106): a 0.5 m
// wood box falls 1 m onto the flat Course.Ground field and sleeps on it. At
// heartbeat 54, more than a second after the sleep, the scene swaps the field under
// the resting box (JoltScene.SetTerrain 3552-3615, the swap core 3583-3607), sets
// the water to 21.5 m (SetWaterLevel 3691-3695, backend SetWaterHeight 4604-4609),
// and records what the swap did: the terrain body handle before and after (the old
// handle is released and the new body takes its slot at the next generation), the
// shape handles, a terrain ray before and after (the new field is the live surface),
// the stored field digest, the capacity counters, the water values and the
// post-swap heartbeats. A non-finite water value is then set: the scene stores it
// and the backend refuses it and counts the refusal. The avatar un-bury pass
// (ReGroundAvatarsOnTerrainChange 3672-3689) has no avatar here; that lift stays on
// P3.14a. The refusal of a swap that cannot allocate is the terrain refusal
// recording (P3.63). Two reads must match.

using System.Globalization;
using System.Reflection;
using System.Text;
using Num = System.Numerics;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Region.PhysicsModules.Jolt;
using OpenSim.Region.PhysicsModules.Jolt.Backend;
using OpenSim.Region.PhysicsModules.Jolt.Harness;

namespace Ferroan.JoltConfigOracle;

static partial class RecordOracle
{
    /// <summary>The heartbeat whose input runs the swap. The box sleeps at index 42
    /// in this scene (rest.txt), which leaves 12 heartbeats, more than the 1 s margin.</summary>
    const int SwapBeat = 54;

    /// <summary>The new field: flat, 3 m below Course.Ground, so the resting box has
    /// air under it and the ray tells the old surface from the new one.</summary>
    const float SwapGround = 22f;

    /// <summary>The water value as its own input: neither the init water (20) nor the ground.</summary>
    const float SwapWater = 21.5f;

    /// <summary>72 heartbeats at 11 Hz: the swap at 54 leaves 18 post-swap samples.</summary>
    const float SwapDuration = 6.5f;

    const int SwapRayUp = 5000;
    const int SwapRayLength = 10000;

    static string TerrainSwapText()
    {
        string first = CaptureTerrainSwap();
        string second = CaptureTerrainSwap();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("terrain swap recording differed between two reads");
        return first;
    }

    static string CaptureTerrainSwap()
    {
        // State the Input closure fills while the run goes, read after it.
        var state = new TerrainSwapState();
        var scenario = new Scenario
        {
            Name = "terrain-swap",
            DefaultDuration = _ => SwapDuration,
            Setup = run =>
            {
                // The rest-ground box (ContactScenarios.cs 68-81 and 103-106): the 0.5 m
                // wood box, 1 m above the ground at (128, 128), watched for sleep.
                HarnessPart box = PhantomScenarios.AddPart(
                    run,
                    "box",
                    ContactScenarios.BoxSize,
                    new Vector3(128f, 128f, run.GroundAt(128f, 128f) + 1f + ContactScenarios.BoxSize.Z * 0.5f),
                    true,
                    false,
                    false,
                    true);
                box.Actor.Friction = 0.6f;
                box.Actor.Restitution = 0.5f;
                run.Actor = box.Actor;
                run.ActorSize = ContactScenarios.BoxSize;
                state.Box = box;
            },
            Input = run =>
            {
                // WatchSleep (ContactScenarios.cs 41-53): the first heartbeat at which the
                // engine has the body asleep after it has been awake. The actor's prim type
                // is internal to the module, so the sleep flags go through reflection.
                if (state.Box.Actor != null)
                {
                    object actor = state.Box.Actor;
                    bool awake = (bool)Member(actor, "BodyAwake");
                    if (awake)
                        state.WasAwake = true;
                    bool asleep = (bool)Member(actor, "PhysicalAndAsleep");
                    if (asleep && state.WasAwake && double.IsNaN(state.SleptAt))
                    {
                        state.SleptAt = run.Now;
                        state.SleepIndex = run.Heartbeats;
                    }
                    if (run.Heartbeats > SwapBeat && awake && state.WokeAfter < 0)
                        state.WokeAfter = run.Heartbeats;
                }
                if (run.Heartbeats == SwapBeat)
                    SwapInputs(run, state);
            },
        };
        var options = new HarnessOptions { RateHz = 11.0, PhysicsRateHz = 0.0 };
        RunResult result = Harness.Run(scenario, options);
        if (result.PhysicsRateHz != 0)
            throw new InvalidOperationException("terrain swap physics rate was " + result.PhysicsRateHz.ToString("R", CultureInfo.InvariantCulture));
        return TerrainSwapText(result, state);
    }

    /// <summary>The swap input at heartbeat 54: the resting box, the old surface, then
    /// the new field, the water, and the new surface with the old handle released.</summary>
    private static void SwapInputs(Run run, TerrainSwapState state)
    {
        if (double.IsNaN(state.SleptAt))
            throw new InvalidOperationException("the box never slept before the swap");
        if (!(run.Now - state.SleptAt >= 1.0 - 1e-9))
            throw new InvalidOperationException("the box slept less than a second before the swap");
        if (state.Box.Actor == null || !(bool)Member(state.Box.Actor, "PhysicalAndAsleep"))
            throw new InvalidOperationException("the box was not asleep at the swap");
        JoltScene scene = (JoltScene)run.PhysicsScene;
        IPhysicsBackend backend = (IPhysicsBackend)Member(scene, "_backend");

        // Before: the counters, the handles, the old surface and the init water.
        PhysicsCapacityStats before = run.Capacity;
        state.LiveBefore = before.LiveBodyCount;
        state.MissingBefore = before.TerrainBodyMissing;
        state.FailuresBefore = before.BodyCreateFailures;
        state.RejectedBefore = before.RejectedNonFinite;
        state.ShapesBefore = before.LiveShapeCount;
        state.BodyBefore = ((BodyId)Member(backend, "_terrainBody")).Value;
        state.ShapeBefore = ((ShapeId)Member(scene, "_terrainShape")).Value;
        state.HeightBefore = TerrainHeightAt(scene, 128f, 128f);
        state.WaterLevelInit = (float)Member(scene, "WaterLevel");
        state.WaterBackendInit = (float)Member(backend, "_waterHeight");
        state.RayBefore = TerrainRay(backend);

        // The swap itself, as TerrainModule does it on a tainted edit: the region map,
        // then the water value as its own input.
        scene.SetTerrain(FlatMap(SwapGround));
        scene.SetWaterLevel(SwapWater);

        // After: the body took the released handle's slot at the next generation, the
        // shape handle is the new one, the ray hits the new surface, the stored field is
        // the padded new one and the water reads back at the backend.
        PhysicsCapacityStats after = run.Capacity;
        state.LiveAfter = after.LiveBodyCount;
        state.MissingAfter = after.TerrainBodyMissing;
        state.FailuresAfter = after.BodyCreateFailures;
        state.ShapesAfter = after.LiveShapeCount;
        state.BodyAfter = ((BodyId)Member(backend, "_terrainBody")).Value;
        state.ShapeAfter = ((ShapeId)Member(scene, "_terrainShape")).Value;
        state.HeightAfter = TerrainHeightAt(scene, 128f, 128f);
        float[] stored = (float[])Member(scene, "_terrainField");
        state.FieldEdge = (int)Member(scene, "_terrainFieldM");
        RequireFlatField(stored, state.FieldEdge);
        state.FieldSha = FieldSha(stored);
        state.RayAfter = TerrainRay(backend);
        state.WaterLevel = (float)Member(scene, "WaterLevel");
        state.WaterBackend = (float)Member(backend, "_waterHeight");

        // A non-finite water value: the scene stores it (SetWaterLevel 3691-3694 sets
        // WaterLevel before the backend call) and the backend refuses it, keeping the
        // value it has and counting the refusal (4604-4609).
        scene.SetWaterLevel(float.NaN);
        state.WaterLevelNan = (float)Member(scene, "WaterLevel");
        state.WaterBackendNan = (float)Member(backend, "_waterHeight");
        state.RejectedAfter = run.Capacity.RejectedNonFinite;
        if (state.RejectedAfter != state.RejectedBefore + 1)
            throw new InvalidOperationException("the non-finite water was not counted once");
    }

    static string TerrainSwapText(RunResult result, TerrainSwapState state)
    {
        int frames = result.Samples.Count;
        if (frames <= SwapBeat)
            throw new InvalidOperationException("the run ended at the swap");
        Sample rest = result.Samples[SwapBeat - 1];
        if (rest.Active != 0)
            throw new InvalidOperationException("the box was awake on the sample before the swap");

        var text = new StringBuilder();
        text.Append("format 1\n");
        text.Append("channel harness\n");
        text.Append("scenario terrain-swap\n");
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("source_setterrain JoltScene.cs 3552-3615\n");
        text.Append("source_swap JoltScene.cs 3583-3607\n");
        text.Append("source_reground JoltScene.cs 3672-3689\n");
        text.Append("source_water JoltScene.cs 3691-3695\n");
        text.Append("source_backend JoltPhysicsBackend.cs 4542-4602\n");
        text.Append("source_water_backend JoltPhysicsBackend.cs 4604-4609\n");
        text.Append("source_release JoltPhysicsBackend.cs 1997-2014\n");
        text.Append("source_cook JoltPhysicsBackend.cs 1866-1957\n");
        text.Append("source_rest ContactScenarios.cs 68-81\n");
        text.Append("source_rest_ground ContactScenarios.cs 103-106\n");
        text.Append("source_init PhysicsScene.cs 118-122\n");
        text.Append("swap_beat ").Append(SwapBeat.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("new_ground ").Append(F(SwapGround)).Append('\n');
        text.Append("water_value ").Append(F(SwapWater)).Append('\n');
        text.Append("rate_hz 11\n");
        text.Append("physics_rate_hz 0\n");
        text.Append("reads 2\n");
        text.Append("case swap\n");
        text.Append("slept_at ").Append(D(state.SleptAt)).Append('\n');
        text.Append("sleep_index ").Append(state.SleepIndex.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("margin_beats ").Append((SwapBeat - state.SleepIndex).ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("sleeps_at_swap 1\n");
        text.Append("rest_pos ").Append(F(rest.Position.X)).Append(' ').Append(F(rest.Position.Y)).Append(' ').Append(F(rest.Position.Z)).Append('\n');
        text.Append("rest_vel ").Append(F(rest.Velocity.X)).Append(' ').Append(F(rest.Velocity.Y)).Append(' ').Append(F(rest.Velocity.Z)).Append('\n');
        text.Append("rest_quat ").Append(F(rest.Rotation.X)).Append(' ').Append(F(rest.Rotation.Y)).Append(' ').Append(F(rest.Rotation.Z)).Append(' ').Append(F(rest.Rotation.W)).Append('\n');
        text.Append("rest_awake ").Append(rest.Active.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("water_init_level ").Append(F(state.WaterLevelInit)).Append('\n');
        text.Append("water_init_backend ").Append(F(state.WaterBackendInit)).Append('\n');
        text.Append("terrain_body_before ").Append(state.BodyBefore.ToString("X8", CultureInfo.InvariantCulture)).Append('\n');
        text.Append("terrain_shape_before ").Append(state.ShapeBefore.ToString("X8", CultureInfo.InvariantCulture)).Append('\n');
        text.Append("live_before ").Append(state.LiveBefore.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("missing_before ").Append(state.MissingBefore ? "true" : "false").Append('\n');
        text.Append("failures_before ").Append(state.FailuresBefore.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("shapes_before ").Append(state.ShapesBefore.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("rejected_before ").Append(state.RejectedBefore.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("height_before ").Append(F(state.HeightBefore)).Append('\n');
        text.Append("ray_before ").Append(state.RayBefore).Append('\n');
        text.Append("terrain_body_after ").Append(state.BodyAfter.ToString("X8", CultureInfo.InvariantCulture)).Append('\n');
        text.Append("terrain_shape_after ").Append(state.ShapeAfter.ToString("X8", CultureInfo.InvariantCulture)).Append('\n');
        // The new terrain body takes the slot the released handle freed, one generation up.
        uint slotBefore = state.BodyBefore & 0x00FF_FFFFu;
        uint genBefore = state.BodyBefore >> 24;
        uint slotAfter = state.BodyAfter & 0x00FF_FFFFu;
        uint genAfter = state.BodyAfter >> 24;
        if (slotAfter != slotBefore || genAfter != genBefore + 1)
            throw new InvalidOperationException("the new terrain body did not take the released slot: "
                + state.BodyBefore.ToString("X8", CultureInfo.InvariantCulture) + " -> "
                + state.BodyAfter.ToString("X8", CultureInfo.InvariantCulture));
        text.Append("body_slot_reused 1\n");
        text.Append("live_after ").Append(state.LiveAfter.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("missing_after ").Append(state.MissingAfter ? "true" : "false").Append('\n');
        text.Append("failures_after ").Append(state.FailuresAfter.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("shapes_after ").Append(state.ShapesAfter.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("height_after ").Append(F(state.HeightAfter)).Append('\n');
        text.Append("field_edge ").Append(state.FieldEdge.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("field_samples ").Append((state.FieldEdge * state.FieldEdge).ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("field_exact 1\n");
        text.Append("field_sha ").Append(state.FieldSha).Append('\n');
        text.Append("ray_after ").Append(state.RayAfter).Append('\n');
        text.Append("water_level ").Append(F(state.WaterLevel)).Append('\n');
        text.Append("water_backend ").Append(F(state.WaterBackend)).Append('\n');
        text.Append("water_nan_level ").Append(F(state.WaterLevelNan)).Append('\n');
        text.Append("water_nan_backend ").Append(F(state.WaterBackendNan)).Append('\n');
        text.Append("rejected_after ").Append(state.RejectedAfter.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("woke_after ").Append(state.WokeAfter < 0 ? "none" : state.WokeAfter.ToString(CultureInfo.InvariantCulture)).Append('\n');
        int beats = frames - SwapBeat;
        text.Append("beats ").Append(beats.ToString(CultureInfo.InvariantCulture)).Append('\n');
        for (int k = SwapBeat; k < frames; k++)
        {
            Sample s = result.Samples[k];
            text.Append("beat ").Append(k.ToString(CultureInfo.InvariantCulture))
                .Append(" pos ").Append(F(s.Position.X)).Append(' ').Append(F(s.Position.Y)).Append(' ').Append(F(s.Position.Z))
                .Append(" vel ").Append(F(s.Velocity.X)).Append(' ').Append(F(s.Velocity.Y)).Append(' ').Append(F(s.Velocity.Z))
                .Append(" quat ").Append(F(s.Rotation.X)).Append(' ').Append(F(s.Rotation.Y)).Append(' ').Append(F(s.Rotation.Z)).Append(' ').Append(F(s.Rotation.W))
                .Append(" awake ").Append(s.Active.ToString(CultureInfo.InvariantCulture))
                .Append('\n');
        }
        return text.ToString().Replace("\r\n", "\n");
    }

    /// <summary>The state one capture collects: the sleep watch, the swap inputs and
    /// the post-swap wake watch.</summary>
    private sealed class TerrainSwapState
    {
        internal HarnessPart Box;
        internal bool WasAwake;
        internal double SleptAt = double.NaN;
        internal int SleepIndex = -1;
        internal int WokeAfter = -1;
        internal int LiveBefore, LiveAfter;
        internal bool MissingBefore = true, MissingAfter = true;
        internal long FailuresBefore = -1, FailuresAfter = -1;
        internal long RejectedBefore = -1, RejectedAfter = -1;
        internal int ShapesBefore = -1, ShapesAfter = -1;
        internal uint BodyBefore, BodyAfter, ShapeBefore, ShapeAfter;
        internal float HeightBefore = float.NaN, HeightAfter = float.NaN;
        internal float WaterLevelInit = float.NaN, WaterBackendInit = float.NaN;
        internal float WaterLevel = float.NaN, WaterBackend = float.NaN;
        internal float WaterLevelNan = float.NaN, WaterBackendNan = float.NaN;
        internal string RayBefore = "", RayAfter = "";
        internal int FieldEdge;
        internal string FieldSha = "";
    }

    static float[] FlatMap(float height)
    {
        var map = new float[RestRegion * RestRegion];
        for (int i = 0; i < map.Length; i++)
            map[i] = height;
        return map;
    }

    /// <summary>The stored field is the padded (N+1) square of the new map: the far
    /// edge included, every sample the new height.</summary>
    static void RequireFlatField(float[] stored, int edge)
    {
        int expect = Math.Max(RestRegion, RestRegion) + 1;
        if (edge != expect || stored == null || stored.Length != expect * expect)
            throw new InvalidOperationException("the swapped field was not the (N+1) square");
        for (int i = 0; i < stored.Length; i++)
            if (stored[i] != SwapGround)
                throw new InvalidOperationException("the swapped field sample " + i.ToString(CultureInfo.InvariantCulture) + " was not flat");
    }

    static string TerrainRay(IPhysicsBackend backend)
    {
        if (!backend.RayCast(
                new Num.Vector3(128f, 128f, SwapRayUp),
                new Num.Vector3(0f, 0f, -1f),
                SwapRayLength,
                QueryFilter.Terrain,
                out RayHit hit))
            throw new InvalidOperationException("the terrain ray missed");
        return "hit " + hit.Body.Value.ToString("X8", CultureInfo.InvariantCulture)
            + " " + hit.UserData.ToString(CultureInfo.InvariantCulture)
            + " " + F(hit.Point.X) + " " + F(hit.Point.Y) + " " + F(hit.Point.Z)
            + " " + F(hit.Normal.X) + " " + F(hit.Normal.Y) + " " + F(hit.Normal.Z)
            + " " + F(hit.Distance);
    }

    static float TerrainHeightAt(JoltScene scene, float x, float y)
    {
        MethodInfo height = typeof(JoltScene).GetMethod("TerrainHeightAt", Inst)
            ?? throw new InvalidOperationException("TerrainHeightAt is missing");
        object raw = height.Invoke(scene, new object[] { x, y });
        return raw is float value ? value : throw new InvalidOperationException("TerrainHeightAt did not return a float");
    }
}