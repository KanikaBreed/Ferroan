// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// The cast-ray recording's scene and ray (P4.G8.8, Q471) through the pin's own
// JoltScene: the flat 20 m heightmap and the vertical ray the recording's
// default case casts, answered by the five-argument RaycastWorld
// (JoltScene.cs 2283-2284) with the filter the body's default-options walk
// builds (LSLSystemAPI.cs 17631-17651: BackFaceCull plus one flag per type the
// cast does not reject) and the asked count min(256, count + ownPrims) = 2 of
// the default case (count 1, the one-prim host's ownPrims 1).
//
// The scenario exists because no C# arithmetic produces Jolt's heightfield
// answer: the script-oracle recording's stand-in
// (tools/script-oracle/Sets/CastRay.cs) scripts this hit's bits - the position
// z, the normal's odd y and the depth it derives from them - because the probe
// that first measured them ran on the Ferroan side. This recording takes the
// three bit groups from the pin's own module and the deterministic joltc the
// pin records, so the bits have a pin-side capture: the Rust replay
// (crates/ferroan-physics/tests/cast_terrain_bits.rs) rebuilds the recording's
// scene and requires Ferroan's native link to answer the recorded bits exactly,
// and ties them to the stand-in's constants.
//
// The scene is the recording's: the 256x256 flat map at 20.0 and the ray
// <128,128,52> to <128,128,20>, the case the boxes section's default cast
// rides. The harness samples an actor every heartbeat (Harness.Read reads
// r.Actor), so the scene holds one static 1 m box as that actor, 96 m west and
// south of the ray's column and never cast at; the fixture records its shape
// line so the replay rebuilds the same scene. The harness takes the course's
// water level (Course.Water, 20 m); water has no body (ToQueryFilter's
// comment, JoltScene.cs 2483-2484) and no dynamic body is in the scene, so
// the level never reaches the cast and the fixture does not record it, as the
// sit-ray and ray-budget recordings do not.
//
// Every ContactResult is recorded as float bits: the ConsumerID (0 for the
// terrain), the point, the face normal and the depth from the caller's start
// (CastAll's `from + hits[i].Distance`, JoltScene.cs 2448). The filter bits are
// the pinned ToQueryFilter's answer, recorded beside the case, and the two reads
// must match. A refused or cut-short cast answers no hits: the scenario asserts
// the one terrain hit, so the recording cannot silently carry an empty answer.
//
// The recording raises [Jolt] RayCastSimulatorBudgetMs to an hour, as the
// camera, landing and rez recordings raise their budgets: BudgetFor
// (JoltScene.cs 2359) charges every filtered cast to the simulator's budget, a
// cast it refuses or cuts short answers no hits, and a busy machine must not
// move a recording. The production default (5 ms) is unchanged.

using System.Reflection;
using System.Text;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Region.PhysicsModules.Jolt;
using OpenSim.Region.PhysicsModules.Jolt.Harness;
using OpenSim.Region.PhysicsModules.SharedBase;

namespace Ferroan.JoltConfigOracle;

static partial class RecordOracle
{
    // The recording's scene and ray: the flat 20 m map and MainRay
    // (<128,128,52> to <128,128,20>), and the asked count the default case's
    // own-prims term gives (LSLSystemAPI.cs 17649-17651).
    const float CastRayTerrainGround = 20f;
    const float CastRayBudgetMs = 3_600_000f;
    const int CastRayAsked = 2;

    // The harness's sampled actor: a static 1 m box far from the ray's column,
    // never cast at. Harness.Read reads r.Actor every heartbeat, so the scene
    // holds this one body; the fixture records it so the replay rebuilds the
    // same scene.
    const uint CastRayActorLocal = 7490;
    static readonly Vector3 CastRayActorSize = new(1f, 1f, 1f);
    static readonly Vector3 CastRayActorPosition = new(32f, 32f, 21f);

    static void HoldCastRayTerrainBudget(PhysicsScene scene)
    {
        if (scene is not JoltScene jolt)
            throw new InvalidOperationException("the harness scene is not a JoltScene");
        object config = typeof(JoltScene).GetField("_joltConfig", BindingFlags.Instance | BindingFlags.NonPublic)?.GetValue(jolt)
            ?? throw new InvalidOperationException("JoltScene has no config");
        FieldInfo budget = config.GetType().GetField("RayCastSimulatorBudgetMs")
            ?? throw new InvalidOperationException("JoltConfig has no RayCastSimulatorBudgetMs");
        budget.SetValue(config, CastRayBudgetMs);
    }

    static string CastRayTerrainText()
    {
        string first = CaptureCastRayTerrain();
        string second = CaptureCastRayTerrain();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("cast-ray terrain recording differed between two reads");
        return first;
    }

    static string CaptureCastRayTerrain()
    {
        var text = new StringBuilder("format 1\n");
        text.Append("scenario cast-ray-terrain\n");
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("source LSLSystemAPI.cs 17584-17585 17598-17623 17631-17651 JoltScene.cs 2283-2284 2359 2415-2453 2461-2481 2485-2494\n");
        text.Append("backend JoltPhysicsBackend.RayCasts.cs 222-341\n");
        MethodInfo toQuery = typeof(JoltScene).GetMethod("ToQueryFilter", BindingFlags.NonPublic | BindingFlags.Static)
            ?? throw new InvalidOperationException("ToQueryFilter was not found");
        // The flag set the body's default-options walk builds (LSLSystemAPI.cs
        // 17635-17641), in its order: the recording's stand-in rejects nothing.
        RayFilterFlags rayfilter = RayFilterFlags.BackFaceCull;
        rayfilter |= RayFilterFlags.land;
        rayfilter |= RayFilterFlags.agent;
        rayfilter |= RayFilterFlags.physical;
        rayfilter |= RayFilterFlags.nonphysical;
        object filter = toQuery.Invoke(null, new object[] { rayfilter })
            ?? throw new InvalidOperationException("ToQueryFilter returned null");
        text.Append("filter_bits ").Append(Convert.ToUInt32(filter)).Append('\n');
        text.Append("hit_count ").Append(CastRayAsked).Append('\n');
        text.Append("terrain ").Append(F(CastRayTerrainGround)).Append('\n');
        // The harness's sampled actor, in the shape format the rez-ray
        // recording and its replay share: static, off the ray's column.
        text.Append($"shape {CastRayActorLocal} size {F(CastRayActorSize.X)} {F(CastRayActorSize.Y)} {F(CastRayActorSize.Z)} pos {F(CastRayActorPosition.X)} {F(CastRayActorPosition.Y)} {F(CastRayActorPosition.Z)} physical 0\n");
        Vector3 start = new(128f, 128f, 52f);
        Vector3 end = new(128f, 128f, 20f);
        text.Append($"case main start {F(start.X)} {F(start.Y)} {F(start.Z)} end {F(end.X)} {F(end.Y)} {F(end.Z)}\n");
        var lines = new List<string>();
        var scenario = new Scenario
        {
            Name = "cast-ray-terrain",
            DefaultDuration = _ => 2f / 11f,
            World = _ => (Enumerable.Repeat(CastRayTerrainGround, 256 * 256).ToArray(), Course.Water),
            Setup = run =>
            {
                HoldCastRayTerrainBudget(run.PhysicsScene);
                PhysicsActor actor = run.AddPart(PrimitiveBaseShape.CreateBox(), CastRayActorSize,
                    CastRayActorPosition, Quaternion.Identity, false, CastRayActorLocal);
                run.Actor = actor;
                run.ActorSize = CastRayActorSize;
            },
            Input = run =>
            {
                if (run.Heartbeats != 1) return;
                PhysicsScene scene = run.PhysicsScene;
                if (!scene.SupportsRaycastWorldFiltered())
                    throw new InvalidOperationException("the harness scene does not support filtered rays");
                // The body's own direction and length (LSLSystemAPI.cs
                // 17584-17585 and 17650-17651): dir * (1 / dist), the asked
                // count, and the five-argument entry the walk answers through.
                Vector3 dir = end - start;
                float dist = dir.Length();
                Vector3 direction = dir * (1 / dist);
                var results = (List<ContactResult>)scene.RaycastWorld(
                    start, direction, dist, CastRayAsked, rayfilter);
                lines.Add($"cast main origin {F(start.X)} {F(start.Y)} {F(start.Z)} dir {F(direction.X)} {F(direction.Y)} {F(direction.Z)} len {F(dist)} count {CastRayAsked}");
                foreach (ContactResult hit in results)
                    lines.Add($"hit main id {hit.ConsumerID} pos {F(hit.Pos.X)} {F(hit.Pos.Y)} {F(hit.Pos.Z)} normal {F(hit.Normal.X)} {F(hit.Normal.Y)} {F(hit.Normal.Z)} depth {F(hit.Depth)}");
            },
        };
        Harness.Run(scenario, new HarnessOptions { RateHz = 11, PhysicsRateHz = 0, Duration = 2f / 11f, WarmUpStep = false });
        // The one cast and its one terrain hit: a refused or cut-short cast
        // answers no hits, and the recording must not carry that silently.
        if (lines.Count != 2)
            throw new InvalidOperationException($"the cast-ray terrain recording holds {lines.Count} lines, expected the cast and its one terrain hit");
        foreach (string line in lines)
            text.Append(line).Append('\n');
        return text.ToString().Replace("\r\n", "\n");
    }
}