// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The arrival landing ray (P3.16) against static, phantom, dynamic and
// stacked boxes, on the stock rate-0 harness. Each case casts the way
// ScenePresence.MakeRootAgent casts (ScenePresence.cs 1543-1602): down from
// physTestHeight, through the five-argument JoltScene.RaycastWorld
// (JoltScene.cs 2283-2284), CastAll (2415-2448) and RayCastLimited, with
// RayFilterFlags.BackFaceCull | RayFilterFlags.PrimsNonPhantomAgents and
// PhysNumberCollisions hits. The filter bits are the pinned ToQueryFilter's
// answer, recorded beside the cases. Every ContactResult is recorded as float
// bits. The gate cases answer without a cast: no teleport flags, carried, a
// moved landing point. The via-location and via-hg cases cast on their flag
// branch alone. Two reads must match.
//
// The recording raises [Jolt] RayCastSimulatorBudgetMs to an hour, as the
// camera recordings raise the camera budget: a cast the simulator's budget
// refuses or cuts short answers no hits, and a busy machine must not move a
// recording. The production default (5 ms) is unchanged.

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
    // ScenePresence.cs 1418-1421 and Constants.cs 109-152. The teleport bits
    // are read from the pinned enum, not retyped: the recording emits them
    // (teleport_bits) and the Rust replay asserts the same values, so a
    // mis-transcribed bit cannot pass both sides.
    const float LandingSearchHeight = 300f;
    const int LandingCollisions = 30;
    const uint ViaLocation = (uint)TeleportFlags.ViaLocation;
    const uint ViaLogin = (uint)TeleportFlags.ViaLogin;
    const uint ViaRegionID = (uint)TeleportFlags.ViaRegionID;
    const uint ViaHGLogin = (uint)TeleportFlags.ViaHGLogin;
    const float LandingBudgetMs = 3_600_000f;

    // The height the cases arrive with: 2 m, so the policy's
    // localAVHalfHeight is 1 m (ScenePresence.cs 1534-1537).
    const float LandingAvatarHeight = 2f;

    const float LandingGround = 25f;

    sealed class LandingShape
    {
        public uint Local;
        public Vector3 Size;
        public Vector3 Position;
        public bool Physical;
        public bool Phantom;
    }

    sealed class LandingCase
    {
        public string Name;
        public Vector2 Column;
        public float Ask;
        public uint Flags;
        public bool Carried;
        public bool Changed;
        public LandingShape[] Shapes = System.Array.Empty<LandingShape>();
    }

    static LandingShape Box(uint local, Vector3 size, Vector3 position, bool physical = false, bool phantom = false)
        => new LandingShape { Local = local, Size = size, Position = position, Physical = physical, Phantom = phantom };

    // The gate the block checks before it casts (ScenePresence.cs 1547-1552,
    // without the carried, moved and engine-support terms, which the cases
    // set, and the test-height term, which every ask passes).
    static bool Lands(LandingCase c)
        => !c.Carried
            && !c.Changed
            && ((c.Flags & (ViaLogin | ViaRegionID)) == (ViaLogin | ViaRegionID)
                || (c.Flags & ViaLocation) != 0
                || (c.Flags & ViaHGLogin) != 0);

    // Twelve cast cases and three gate cases over flat 25 m terrain. The
    // columns are 32 m apart, so no case's ray passes another's box. The gate
    // cases carry a box of their own: an implementation that cast anyway
    // would hit it and the recording would differ.
    static readonly LandingCase[] LandingCases =
    {
        // One static box under the arrival point: the ray hits the box.
        new LandingCase
        {
            Name = "box", Column = new Vector2(64.5f, 64.5f), Ask = 30f,
            Flags = ViaLogin | ViaRegionID,
            Shapes = new[] { Box(7301u, new Vector3(4f, 4f, 1f), new Vector3(64.5f, 64.5f, 40f)) },
        },
        // A static box with a physical phantom box at the same place: the
        // landing filter excludes the phantom, so only the static one hits.
        new LandingCase
        {
            Name = "phantom", Column = new Vector2(96.5f, 64.5f), Ask = 30f,
            Flags = ViaLogin | ViaRegionID,
            Shapes = new[]
            {
                Box(7311u, new Vector3(4f, 4f, 1f), new Vector3(96.5f, 64.5f, 40f)),
                Box(7312u, new Vector3(4f, 4f, 1f), new Vector3(96.5f, 64.5f, 40f), physical: true, phantom: true),
            },
        },
        // Two static boxes 30 m apart in one column: the skip-gap walk picks
        // the deeper hit, not the first.
        new LandingCase
        {
            Name = "stack", Column = new Vector2(128.5f, 64.5f), Ask = 30f,
            Flags = ViaLogin | ViaRegionID,
            Shapes = new[]
            {
                Box(7321u, new Vector3(4f, 4f, 1f), new Vector3(128.5f, 64.5f, 40f)),
                Box(7322u, new Vector3(4f, 4f, 1f), new Vector3(128.5f, 64.5f, 70f)),
            },
        },
        // One static box whose top is more than PhysMinSkipGap +
        // PhysSkipGapDelta above the ground: the block breaks and nothing is
        // landed.
        new LandingCase
        {
            Name = "far", Column = new Vector2(160.5f, 64.5f), Ask = 30f,
            Flags = ViaLogin | ViaRegionID,
            Shapes = new[] { Box(7331u, new Vector3(4f, 4f, 1f), new Vector3(160.5f, 64.5f, 80f)) },
        },
        // No prim in the column: the filter has no terrain layer, so the ray
        // answers nothing and the scene's own rule keeps the ground. The ask
        // is below the lifted ground, so the lift runs.
        new LandingCase
        {
            Name = "bare", Column = new Vector2(192.5f, 64.5f), Ask = 20f,
            Flags = ViaLogin | ViaRegionID,
        },
        // A physical box (buoyancy 1, so it holds its place): the Dynamic
        // layer is in the landing filter.
        new LandingCase
        {
            Name = "dynamic", Column = new Vector2(224.5f, 64.5f), Ask = 30f,
            Flags = ViaLogin | ViaRegionID,
            Shapes = new[] { Box(7341u, new Vector3(4f, 4f, 1f), new Vector3(224.5f, 64.5f, 40f), physical: true) },
        },
        // Eighteen static boxes one metre apart in one column: more hits than
        // a sixteen-hit collector would keep, so the hit count and the sort
        // over more than sixteen keys are recorded.
        new LandingCase
        {
            Name = "many", Column = new Vector2(64.5f, 128.5f), Ask = 30f,
            Flags = ViaLogin | ViaRegionID,
            Shapes = Enumerable.Range(0, 18)
                .Select(i => Box(7351u + (uint)i, new Vector3(2f, 2f, 0.5f), new Vector3(64.5f, 128.5f, 30.25f + i)))
                .ToArray(),
        },
        // Three static boxes in one column whose depths run 228, 250 and 272
        // (tops 72, 50 and 28): the walk selects the middle hit at i=1
        // (250 >= 248) and breaks there (250 >= maxDepth 244.99), landing on
        // the middle box. Without the break the walk would carry to the third
        // hit (272 >= 270) and select it: the break changes the choice.
        new LandingCase
        {
            Name = "walk-break", Column = new Vector2(64.5f, 160.5f), Ask = 30f,
            Flags = ViaLogin | ViaRegionID,
            Shapes = new[]
            {
                Box(7395u, new Vector3(4f, 4f, 1f), new Vector3(64.5f, 160.5f, 71.5f)),
                Box(7396u, new Vector3(4f, 4f, 1f), new Vector3(64.5f, 160.5f, 49.5f)),
                Box(7397u, new Vector3(4f, 4f, 1f), new Vector3(64.5f, 160.5f, 27.5f)),
            },
        },
        // The ViaLocation flag branch alone casts.
        new LandingCase
        {
            Name = "via-location", Column = new Vector2(192.5f, 128.5f), Ask = 30f,
            Flags = ViaLocation,
            Shapes = new[] { Box(7361u, new Vector3(4f, 4f, 1f), new Vector3(192.5f, 128.5f, 40f)) },
        },
        // The ViaHGLogin flag branch alone casts.
        new LandingCase
        {
            Name = "via-hg", Column = new Vector2(224.5f, 128.5f), Ask = 30f,
            Flags = ViaHGLogin,
            Shapes = new[] { Box(7362u, new Vector3(4f, 4f, 1f), new Vector3(224.5f, 128.5f, 40f)) },
        },
        // Gate: no teleport flags. No cast.
        new LandingCase
        {
            Name = "gate-flags", Column = new Vector2(96.5f, 128.5f), Ask = 30f, Flags = 0u,
            Shapes = new[] { Box(7371u, new Vector3(4f, 4f, 1f), new Vector3(96.5f, 128.5f, 40f)) },
        },
        // Gate: carried. No cast.
        new LandingCase
        {
            Name = "gate-carried", Column = new Vector2(128.5f, 128.5f), Ask = 30f,
            Flags = ViaLogin | ViaRegionID, Carried = true,
            Shapes = new[] { Box(7381u, new Vector3(4f, 4f, 1f), new Vector3(128.5f, 128.5f, 40f)) },
        },
        // Gate: the landing point was moved. No cast.
        new LandingCase
        {
            Name = "gate-changed", Column = new Vector2(160.5f, 128.5f), Ask = 30f,
            Flags = ViaLogin | ViaRegionID, Changed = true,
            Shapes = new[] { Box(7391u, new Vector3(4f, 4f, 1f), new Vector3(160.5f, 128.5f, 40f)) },
        },
    };

    static void HoldLandingBudget(PhysicsScene scene)
    {
        if (scene is not JoltScene jolt)
            throw new InvalidOperationException("the harness scene is not a JoltScene");
        object config = typeof(JoltScene).GetField("_joltConfig", BindingFlags.Instance | BindingFlags.NonPublic)?.GetValue(jolt)
            ?? throw new InvalidOperationException("JoltScene has no config");
        FieldInfo budget = config.GetType().GetField("RayCastSimulatorBudgetMs")
            ?? throw new InvalidOperationException("JoltConfig has no RayCastSimulatorBudgetMs");
        budget.SetValue(config, LandingBudgetMs);
    }

    static string LandingRayText()
    {
        string first = CaptureLandingRay();
        string second = CaptureLandingRay();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("landing ray recording differed between two reads");
        return first;
    }

    static string CaptureLandingRay()
    {
        var text = new StringBuilder("format 1\n");
        text.Append("scenario landing-ray\n");
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("source ScenePresence.cs 1418-1421 1528-1602 JoltScene.cs 2283-2284 2415-2448 2485-2494\n");
        text.Append("backend JoltPhysicsBackend.RayCasts.cs 222-341\n");
        MethodInfo toQuery = typeof(JoltScene).GetMethod("ToQueryFilter", BindingFlags.NonPublic | BindingFlags.Static)
            ?? throw new InvalidOperationException("ToQueryFilter was not found");
        object filter = toQuery.Invoke(null, new object[] { RayFilterFlags.BackFaceCull | RayFilterFlags.PrimsNonPhantomAgents })
            ?? throw new InvalidOperationException("ToQueryFilter returned null");
        text.Append("filter_bits ").Append(Convert.ToUInt32(filter)).Append('\n');
        text.Append("terrain 41C80000\n");
        text.Append("avatar_height ").Append(F(LandingAvatarHeight)).Append('\n');
        text.Append($"teleport_bits via_location {ViaLocation:X8} via_login {ViaLogin:X8} via_region_id {ViaRegionID:X8} via_hg_login {ViaHGLogin:X8}\n");
        foreach (LandingCase landing in LandingCases)
        {
            text.Append($"case {landing.Name} ground {F(LandingGround)} ask {F(landing.Ask)} flags {landing.Flags:X8} carried {(landing.Carried ? 1 : 0)} changed {(landing.Changed ? 1 : 0)}\n");
            foreach (LandingShape shape in landing.Shapes)
                text.Append($"shape {shape.Local} size {F(shape.Size.X)} {F(shape.Size.Y)} {F(shape.Size.Z)} pos {F(shape.Position.X)} {F(shape.Position.Y)} {F(shape.Position.Z)} physical {(shape.Physical ? 1 : 0)} phantom {(shape.Phantom ? 1 : 0)}\n");
        }
        int casts = 0;
        var lines = new List<string>();
        var scenario = new Scenario
        {
            Name = "landing-ray", DefaultDuration = _ => 2f / 11f,
            World = _ => (Enumerable.Repeat(LandingGround, 256 * 256).ToArray(), 20f),
            Setup = run =>
            {
                HoldLandingBudget(run.PhysicsScene);
                foreach (LandingShape shape in LandingCases.SelectMany(c => c.Shapes))
                {
                    PrimitiveBaseShape prim = PrimitiveBaseShape.CreateBox();
                    PhysicsActor actor = shape.Physical || shape.Phantom
                        ? run.AsSimulatorAdds(run.PhysicsScene.AddPrimShape("harness part", prim, shape.Position, shape.Size,
                            Quaternion.Identity, shape.Physical, shape.Phantom, shape.Local))
                        : run.AddPart(prim, shape.Size, shape.Position, Quaternion.Identity, false, shape.Local);
                    if (shape.Physical)
                        actor.Buoyancy = 1f;
                    run.Actor = actor;
                }
                run.ActorSize = new Vector3(1f);
            },
            Input = run =>
            {
                if (run.Heartbeats != 1) return;
                PhysicsScene scene = run.PhysicsScene;
                if (!scene.SupportsRaycastWorldFiltered())
                    throw new InvalidOperationException("the harness scene does not support filtered rays");
                foreach (LandingCase landing in LandingCases.Where(Lands))
                {
                    // MakeRootAgent's block, in its order (ScenePresence.cs
                    // 1528-1560): the ground lift, the test height, the
                    // distance and the fixed downward cast.
                    float ground = LandingGround + 0.01f;
                    float physTestHeight = LandingSearchHeight < ground + 100f
                        ? ground + 100f
                        : LandingSearchHeight;
                    float half = 0.5f * LandingAvatarHeight;
                    ground += half;
                    float dist = physTestHeight - ground + half;
                    var start = new Vector3(landing.Column.X, landing.Column.Y, physTestHeight);
                    var direction = new Vector3(0f, 0f, -1f);
                    var results = (List<ContactResult>)scene.RaycastWorld(
                        start, direction, dist, LandingCollisions,
                        RayFilterFlags.BackFaceCull | RayFilterFlags.PrimsNonPhantomAgents);
                    casts++;
                    lines.Add($"cast {landing.Name} origin {F(start.X)} {F(start.Y)} {F(start.Z)} dir {F(direction.X)} {F(direction.Y)} {F(direction.Z)} len {F(dist)} count {LandingCollisions}");
                    foreach (ContactResult hit in results)
                        lines.Add($"hit {landing.Name} id {hit.ConsumerID} pos {F(hit.Pos.X)} {F(hit.Pos.Y)} {F(hit.Pos.Z)} normal {F(hit.Normal.X)} {F(hit.Normal.Y)} {F(hit.Normal.Z)} depth {F(hit.Depth)}");
                }
            },
        };
        Harness.Run(scenario, new HarnessOptions { RateHz = 11, PhysicsRateHz = 0, Duration = 2f / 11f, WarmUpStep = false });
        int expected = LandingCases.Count(Lands);
        if (casts != expected)
            throw new InvalidOperationException($"the landing ray cast {casts} of {expected} cases");
        foreach (string line in lines)
            text.Append(line).Append('\n');
        return text.ToString().Replace("\r\n", "\n");
    }
}