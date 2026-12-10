// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// The rez placement ray (P3.16b) against flat terrain with static boxes, on
// the stock rate-0 harness. Each case casts the way Scene.GetNewRezLocation
// casts (Scene.cs 2511-2547): from RayStart along RayEnd - RayStart, one
// metre longer than that segment, through the five-argument
// JoltScene.RaycastWorld (JoltScene.cs 2283-2284), CastAll (2415-2448) and
// RayCastLimited, with RayFilterFlags.BackFaceCull | land | physical |
// nonphysical | LSLPhantom and physcount 4 hits. The filter bits are the
// pinned ToQueryFilter's answer, recorded beside the cases. Every
// ContactResult is recorded as float bits: the ConsumerID (0 for terrain),
// the point, the face normal and the depth from the caller's start.
//
// The cases are chosen so that a wrong cast cannot match them. The rez
// filter carries the terrain layer, which the arrival landing ray's does
// not, so a bare column answers the ground and a nil target takes it
// (Scene.cs 2551-2565) even when a box is in front. A named target that is
// the second hit must be found past the first (2566-2583), and a named
// target that is not among the hits must fall to the first (2585-2591).
// physcount 4 truncates a six-box column, and the extra metre reaches a box
// whose top is below RayEnd. Two gate cases cast nothing: an intersection
// flag and a zero-length ray (2526-2529). A horizontal ray records a side
// face's normal, so the offset is a vector and not only a Z bump. One oblique
// case is not axis-aligned and its squared sum is not exactly representable,
// so the direction's rounding form is pinned: `dir * (1 / dist)` answers one
// bit away from a component-wise division, and a float accumulation of the
// squares answers one bit away from a double one. Two reads must match.
//
// The recording raises [Jolt] RayCastSimulatorBudgetMs to an hour, as the
// camera and landing recordings raise their budgets: a cast the simulator's
// budget refuses or cuts short answers no hits, and a busy machine must not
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
    // Scene.cs 2544's `int physcount = 4` and 2686's placement scale, which
    // AddNewPrim passes to GetNewRezLocation. The filter flags are the
    // pinned enum's, not retyped: the recording emits ToQueryFilter's own
    // answer (filter_bits) and the Rust replay asserts the same mask, so a
    // mis-transcribed flag cannot pass both sides.
    const int RezPhysCount = 4;
    const float RezBudgetMs = 3_600_000f;

    // The scale GetNewRezLocation offsets a hit by: `pos = r.Normal * scale;
    // pos *= 0.5f` (Scene.cs 2557-2559), and the terrain rule's
    // `pos.Z += scale.Z / 2f` (2662). AddNewPrim passes 0.5 on every axis.
    static readonly Vector3 RezScale = new(0.5f, 0.5f, 0.5f);

    const float RezGround = 25f;
    const float RezWater = 20f;

    sealed class RezShape
    {
        public uint Local;
        public Vector3 Size;
        public Vector3 Position;
        public bool Physical;
    }

    sealed class RezCase
    {
        public string Name;
        public Vector3 Start;
        public Vector3 End;
        /// <summary>The rezzed target's local id, or null for a nil
        /// `RayTargetID` (`Scene.cs` 2551 and 2595).</summary>
        public uint? Target;
        /// <summary>`RayEndIsIntersection` (`Scene.cs` 2526).</summary>
        public byte Intersection;
        public RezShape[] Shapes = System.Array.Empty<RezShape>();
    }

    static RezShape RezBox(uint local, Vector3 size, Vector3 position, bool physical = false)
        => new RezShape { Local = local, Size = size, Position = position, Physical = physical };

    static RezCase Down(string name, float x, float y, float from, float to, uint? target = null,
                        byte intersection = 0, params RezShape[] shapes)
        => new RezCase
        {
            Name = name,
            Start = new Vector3(x, y, from),
            End = new Vector3(x, y, to),
            Target = target,
            Intersection = intersection,
            Shapes = shapes,
        };

    // Twelve cases over flat 25 m terrain, in rows 32 m apart so no case's
    // ray passes another's box. A box is 4 x 4 x 1 unless stated, so its top
    // is its Z plus 0.5. The oblique case is the only one with no box, in the
    // Y 128.5 row nothing else occupies.
    static readonly RezCase[] RezCases =
    {
        // A bare column and a nil target: the rez filter carries the terrain
        // layer, so the ground itself is the hit (ConsumerID 0) and the nil
        // target's scan takes it (Scene.cs 2555-2563). The segment runs from
        // 60 m to 20 m, so the extra metre carries the cast to 19 m and past
        // the 25 m ground; a ray that stopped at its own end would answer
        // nothing here and the terrain layer would go unrecorded.
        Down("terrain", 64.5f, 64.5f, 60f, 20f),
        // A static box in front of the ground with a nil target: the scan
        // walks past the box, whose ConsumerID is not 0, and takes the
        // ground behind it. An implementation that kept the first hit would
        // place the prim on the box instead.
        Down("box-then-land", 96.5f, 64.5f, 60f, 20f,
            null, 0, RezBox(7401u, new Vector3(4f, 4f, 1f), new Vector3(96.5f, 64.5f, 40f))),
        // The named target is the first hit: the target scan finds it at
        // index 0 (Scene.cs 2568-2582).
        Down("target-first", 128.5f, 64.5f, 60f, 20f,
            7411u, 0, RezBox(7411u, new Vector3(4f, 4f, 1f), new Vector3(128.5f, 64.5f, 40f))),
        // The named target is the SECOND hit, behind a stranger box 10 m
        // higher. The scan must walk past the stranger (index 0) and take
        // index 1: an implementation that kept the first hit would place the
        // prim on the stranger's top, 10 m too high.
        Down("target-second", 160.5f, 64.5f, 60f, 20f,
            7421u, 0,
            RezBox(7420u, new Vector3(4f, 4f, 1f), new Vector3(160.5f, 64.5f, 50f)),
            RezBox(7421u, new Vector3(4f, 4f, 1f), new Vector3(160.5f, 64.5f, 40f))),
        // The named target is not among the hits at all: the scan finds
        // nothing and the block falls to `physresults[0]`, the stranger's
        // top (Scene.cs 2585-2591), not to the terrain rule.
        Down("target-missing", 192.5f, 64.5f, 60f, 20f,
            7499u, 0, RezBox(7431u, new Vector3(4f, 4f, 1f), new Vector3(192.5f, 64.5f, 40f))),
        // No hit on this column names a target, and the ray is horizontal,
        // so it reaches a box's side face: the normal is horizontal and the
        // offset moves X, which a Z-only bump cannot do. The ray stays above
        // the ground, so nothing answers ConsumerID 0 and the block falls to
        // `physresults[0]`.
        new RezCase
        {
            Name = "face-side",
            Start = new Vector3(210.5f, 64.5f, 30f),
            End = new Vector3(240.5f, 64.5f, 30f),
            Target = null,
            Intersection = 0,
            Shapes = new[] { RezBox(7441u, new Vector3(4f, 4f, 4f), new Vector3(224.5f, 64.5f, 30f)) },
        },
        // The box's top is 0.5 m BELOW RayEnd, inside the extra metre
        // `dist += 1.0f` adds (Scene.cs 2533). A cast that used the segment
        // alone stops at RayEnd and answers nothing.
        Down("extra-metre", 64.5f, 96.5f, 60f, 40f,
            null, 0, RezBox(7451u, new Vector3(4f, 4f, 1f), new Vector3(64.5f, 96.5f, 39f))),
        // An oblique rez ray, in a row no other case's box occupies. Its
        // segment is not axis-aligned and its squared sum is not exactly
        // representable, so `dir * (1 / dist)`, a component-wise `dir / dist`,
        // and a float against a double square root of the accumulated sum give
        // three different sets of bits here. Every other case is axis-aligned
        // with a whole-number length, so none of them can tell those forms
        // apart (Scene.cs 2529-2533). The ray descends through the 25 m
        // ground, so it answers the terrain hit and a nil target takes it.
        new RezCase
        {
            Name = "oblique-ground",
            Start = new Vector3(64.0f, 128.5f, 58.5f),
            End = new Vector3(64.5f, 129.5f, 21.2f),
            Target = null,
            Intersection = 0,
        },
        // Six boxes 3.5 m apart in one column, so seven surfaces lie on the
        // ray and `physcount` 4 (Scene.cs 2544) truncates the answer to
        // four. A cast that asked for the landing ray's 30 would record
        // every one.
        Down("many", 96.5f, 96.5f, 60f, 24f,
            null, 0,
            Enumerable.Range(0, 6)
                .Select(i => RezBox(7461u + (uint)i, new Vector3(4f, 4f, 1f),
                    new Vector3(96.5f, 96.5f, 30f + 3.5f * i)))
                .ToArray()),
        // An upward ray with nothing above it: the ground is behind the
        // start, so the cast answers no hits and the placement stays on the
        // terrain rule, `RayEnd` plus half the scale's Z (Scene.cs 2658-2666).
        Down("miss", 128.5f, 96.5f, 30f, 60f),
        // Gate: `RayEndIsIntersection` is 1, so the block never casts
        // (Scene.cs 2526) and the placement is the terrain rule. The box in
        // the column is what an implementation that cast anyway would find.
        Down("gate-intersection", 160.5f, 96.5f, 60f, 40f,
            null, 1, RezBox(7471u, new Vector3(4f, 4f, 1f), new Vector3(160.5f, 96.5f, 40f))),
        // Gate: a zero-length ray, so `dist != 0` fails (Scene.cs 2529) and
        // the block never casts.
        Down("gate-coincident", 192.5f, 96.5f, 45f, 45f,
            null, 0, RezBox(7481u, new Vector3(4f, 4f, 1f), new Vector3(192.5f, 96.5f, 40f))),
    };

    static void HoldRezBudget(PhysicsScene scene)
    {
        if (scene is not JoltScene jolt)
            throw new InvalidOperationException("the harness scene is not a JoltScene");
        object config = typeof(JoltScene).GetField("_joltConfig", BindingFlags.Instance | BindingFlags.NonPublic)?.GetValue(jolt)
            ?? throw new InvalidOperationException("JoltScene has no config");
        FieldInfo budget = config.GetType().GetField("RayCastSimulatorBudgetMs")
            ?? throw new InvalidOperationException("JoltConfig has no RayCastSimulatorBudgetMs");
        budget.SetValue(config, RezBudgetMs);
    }

    static string RezRayText()
    {
        string first = CaptureRezRay();
        string second = CaptureRezRay();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("rez ray recording differed between two reads");
        return first;
    }

    static string CaptureRezRay()
    {
        var text = new StringBuilder("format 1\n");
        text.Append("scenario rez-ray\n");
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("source Scene.cs 2481-2486 2488-2493 2511-2547 2548-2594 2658-2666 PhysicsScene.cs 45-72 80-86 JoltScene.cs 2283-2284 2415-2448 2485-2494\n");
        text.Append("backend JoltPhysicsBackend.RayCasts.cs 222-341\n");
        MethodInfo toQuery = typeof(JoltScene).GetMethod("ToQueryFilter", BindingFlags.NonPublic | BindingFlags.Static)
            ?? throw new InvalidOperationException("ToQueryFilter was not found");
        // The flag set Scene.cs 2537-2541 builds, in its order.
        RayFilterFlags rayfilter = RayFilterFlags.BackFaceCull;
        rayfilter |= RayFilterFlags.land;
        rayfilter |= RayFilterFlags.physical;
        rayfilter |= RayFilterFlags.nonphysical;
        rayfilter |= RayFilterFlags.LSLPhantom;
        object filter = toQuery.Invoke(null, new object[] { rayfilter })
            ?? throw new InvalidOperationException("ToQueryFilter returned null");
        text.Append("filter_bits ").Append(Convert.ToUInt32(filter)).Append('\n');
        text.Append("hit_count ").Append(RezPhysCount).Append('\n');
        text.Append("terrain ").Append(F(RezGround)).Append('\n');
        text.Append("water ").Append(F(RezWater)).Append('\n');
        text.Append($"scale {F(RezScale.X)} {F(RezScale.Y)} {F(RezScale.Z)}\n");
        foreach (RezCase rez in RezCases)
        {
            text.Append($"case {rez.Name} start {F(rez.Start.X)} {F(rez.Start.Y)} {F(rez.Start.Z)} end {F(rez.End.X)} {F(rez.End.Y)} {F(rez.End.Z)}");
            text.Append(rez.Target is uint target ? $" target {target}" : " target nil");
            text.Append($" intersection {rez.Intersection}\n");
            foreach (RezShape shape in rez.Shapes)
                text.Append($"shape {shape.Local} size {F(shape.Size.X)} {F(shape.Size.Y)} {F(shape.Size.Z)} pos {F(shape.Position.X)} {F(shape.Position.Y)} {F(shape.Position.Z)} physical {(shape.Physical ? 1 : 0)}\n");
        }
        int casts = 0;
        var lines = new List<string>();
        var scenario = new Scenario
        {
            Name = "rez-ray", DefaultDuration = _ => 2f / 11f,
            World = _ => (Enumerable.Repeat(RezGround, 256 * 256).ToArray(), RezWater),
            Setup = run =>
            {
                HoldRezBudget(run.PhysicsScene);
                foreach (RezShape shape in RezCases.SelectMany(c => c.Shapes))
                {
                    PhysicsActor actor = run.AddPart(PrimitiveBaseShape.CreateBox(), shape.Size,
                        shape.Position, Quaternion.Identity, shape.Physical, shape.Local);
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
                foreach (RezCase rez in RezCases)
                {
                    // GetNewRezLocation's block, in its order (Scene.cs
                    // 2511-2547): the direction, the length, the extra metre
                    // and the five-argument cast. The two gate terms close
                    // the block before it casts.
                    if (rez.Intersection == (byte)1) continue;
                    Vector3 dir = rez.End - rez.Start;
                    float dist = dir.Length();
                    if (dist == 0) continue;
                    Vector3 direction = dir * (1 / dist);
                    dist += 1.0f;
                    var results = (List<ContactResult>)scene.RaycastWorld(
                        rez.Start, direction, dist, RezPhysCount, rayfilter);
                    casts++;
                    lines.Add($"cast {rez.Name} origin {F(rez.Start.X)} {F(rez.Start.Y)} {F(rez.Start.Z)} dir {F(direction.X)} {F(direction.Y)} {F(direction.Z)} len {F(dist)} count {RezPhysCount}");
                    foreach (ContactResult hit in results)
                        lines.Add($"hit {rez.Name} id {hit.ConsumerID} pos {F(hit.Pos.X)} {F(hit.Pos.Y)} {F(hit.Pos.Z)} normal {F(hit.Normal.X)} {F(hit.Normal.Y)} {F(hit.Normal.Z)} depth {F(hit.Depth)}");
                }
            },
        };
        Harness.Run(scenario, new HarnessOptions { RateHz = 11, PhysicsRateHz = 0, Duration = 2f / 11f, WarmUpStep = false });
        int expected = RezCases.Count(c => c.Intersection != (byte)1 && (c.End - c.Start).Length() != 0);
        if (casts != expected)
            throw new InvalidOperationException($"the rez ray cast {casts} of {expected} cases");
        foreach (string line in lines)
            text.Append(line).Append('\n');
        return text.ToString().Replace("\r\n", "\n");
    }
}