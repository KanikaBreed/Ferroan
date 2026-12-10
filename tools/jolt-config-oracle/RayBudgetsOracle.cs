// Copyright (c) 2026 Ferroan contributors
//
// Quotes the StepClock test clock of
//   Tests/OpenSim.Region.PhysicsModules.Jolt.Scenarios.Prim.Tests/RayCastAndPushLimitTests.cs
//   459-469, Copyright (c) 2026 Legion Builds, whose notice is:
//   "This Source Code Form is subject to the terms of the Mozilla Public
//    License, v. 2.0. If a copy of the MPL was not distributed with this
//    file, You can obtain one at https://mozilla.org/MPL/2.0/."
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4.
// The quoted clock remains available under MPL-2.0; the rest of this file is
// Ferroan's own work, under the MIT licence below.
// SPDX-License-Identifier: MIT

// The two per-heartbeat ray cast budgets and the three entry points that spend
// them (P3.17b), on the stock rate-0 harness with a clock the recording drives.
//
// Every cast goes through the pinned module, never through a stand-in: the
// four-argument JoltScene.RaycastWorld (JoltScene.cs 2274-2281), the
// five-argument one (2283-2284), CastAll (2415-2452) and RaycastActor
// (2293-2337), over JoltPhysicsBackend.RayCasts.cs 173-385. PhysicsBackendSettings.RayCastClock
// (IPhysicsBackend.cs 1154) is the seam, so the clock the budgets read and
// charge on is the recording's own StepClock (RayCastAndPushLimitTests.cs
// 459-469): it counts microseconds and moves on by Step every time it is read,
// so what a cast costs is how often the cast path reads it, the same on every
// machine and under any load.
//
// What is recorded per cast: the status the module answered (the four-argument
// entry throws RayCastTimeExceededException, whose status and message are
// recorded too; the five-argument entry discards it, so its status is read off
// the counters the way RayCastAndPushLimitTests.cs 316-325 does), every
// ContactResult as float bits, the ticks the cast charged its budget and the
// ticks the clock moved across it, and the whole counter set after it - so a
// cast that never reached the backend is distinguishable from one that was
// refused, and a wrong read count cannot pass.
//
// Three runs. "default" holds both budgets at the parser's ceiling of 1000 ms,
// which no cast in it comes near, and records the geometry: a hit, a miss, a
// cast that starts inside a prim, the backface flag on an actor ray, the clip to
// the region widened by RayClipMargin (JoltScene.cs 2411-2413, 2461-2481) and
// the same-body coincident hit ClosestHits collapses (RayCasts.cs 118-124).
// "script-spent" and "simulator-spent" hold one budget at the parser's floor of
// 0.1 ms and the other at the ceiling, which is how the two are drawn separately
// (JoltScene.cs 2266-2271): the spent entry's casts are cut short and then
// refused, and the other entry still hits.
//
// Two reads must match.

using System.Globalization;
using System.Text;
using System.Threading;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Region.PhysicsModules.Jolt;
using OpenSim.Region.PhysicsModules.Jolt.Backend;
using OpenSim.Region.PhysicsModules.Jolt.Harness;
using OpenSim.Region.PhysicsModules.SharedBase;

namespace Ferroan.JoltConfigOracle;

static partial class RecordOracle
{
    /// <summary>A clock the recording drives, for the ray cast budgets
    /// (PhysicsBackendSettings.RayCastClock). It counts microseconds and moves on
    /// by <see cref="Step"/> every time it is read, so what a cast costs is how
    /// often the cast path reads it: the same on every machine and under any load
    /// (<c>RayCastAndPushLimitTests.cs</c> 459-469, quoted).</summary>
    sealed class StepClock : TimeProvider
    {
        private long _now;
        public long Step;
        public override long TimestampFrequency => 1_000_000;
        public override long GetTimestamp() => Interlocked.Add(ref _now, Step) - Step;   // the reading, then the step
        public long Now => Interlocked.Read(ref _now);
    }

    /// <summary>0.25 ms a reading, the pin's own <c>ClockStep</c>
    /// (<c>RayCastAndPushLimitTests.cs</c> 471).</summary>
    const long RayStep = 250;

    /// <summary>The flat terrain under every run, metres.</summary>
    const float RayGround = 25f;

    /// <summary>The parser's ceiling on both budgets (<c>JoltConfig.cs</c> 289-290):
    /// a budget no cast in the run comes near, so the geometry cases are not cut
    /// short by the machine they run on.</summary>
    const float RayHoldMs = 1000f;

    /// <summary>The parser's floor: 100 ticks at the clock's frequency, less than
    /// one reading, so the first cast is cut short and every cast after it is
    /// refused.</summary>
    const float RayEmptyMs = 0.1f;

    /// <summary>Every type a cast may ask for, as the pinned tests ask
    /// (<c>RayCastAndPushLimitTests.cs</c> 34-35).</summary>
    const RayFilterFlags RayAllTypes =
        RayFilterFlags.land | RayFilterFlags.agent | RayFilterFlags.physical | RayFilterFlags.nonphysical | RayFilterFlags.BackFaceCull;

    enum RayEntry
    {
        /// <summary>The four-argument entry: a script's llCastRay, charged to the
        /// script's budget, throwing on a status that is not ok.</summary>
        Script,
        /// <summary>The five-argument filtered entry: charged through BudgetFor,
        /// whose status the caller cannot be told.</summary>
        Filtered,
        /// <summary>RaycastActor: one part, charged to the simulator's budget.</summary>
        Actor,
    }

    sealed class RayBudgetShape
    {
        public uint Local;
        public Vector3 Size;
        public Vector3 Position;
        public bool Physical;
    }

    sealed class RayBudgetCase
    {
        public string Name;
        public RayEntry Entry;
        /// <summary>The part <see cref="RayEntry.Actor"/> casts at; none for the
        /// other two entries.</summary>
        public uint Actor;
        public Vector3 Origin;
        public Vector3 Direction;
        public float Length;
        public int Count;
        public RayFilterFlags Flags;
    }

    sealed class RayBudgetRun
    {
        public string Name;
        public float ScriptMs;
        public float SimulatorMs;
        public RayBudgetShape[] Shapes = Array.Empty<RayBudgetShape>();
        public RayBudgetCase[] Cases = Array.Empty<RayBudgetCase>();
    }

    static RayBudgetShape RayBox(uint local, Vector3 size, Vector3 position, bool physical = false)
        => new RayBudgetShape { Local = local, Size = size, Position = position, Physical = physical };

    static RayBudgetCase RayCase(string name, RayEntry entry, Vector3 origin, Vector3 direction, float length, int count,
                                 RayFilterFlags flags = 0, uint actor = 0)
        => new RayBudgetCase
        {
            Name = name, Entry = entry, Actor = actor, Origin = origin, Direction = direction,
            Length = length, Count = count, Flags = flags,
        };

    // The columns of the "default" run are 32 m apart in y where more than one
    // ray shares an x, so no case's ray passes another's box.
    static readonly RayBudgetShape[] RayDefaultShapes =
    {
        // The two boxes a ray from the west crosses: a 4 x 4 x 1 slab and a cube
        // 12 m beyond it.
        RayBox(7601u, new Vector3(4f, 4f, 1f), new Vector3(64.5f, 64.5f, 40f)),
        RayBox(7602u, new Vector3(1f, 1f, 1f), new Vector3(76.5f, 64.5f, 40f)),
        // A 4 m cube a ray from inside it passes through, and the cube 12 m beyond
        // its far face: what a cast that starts inside finds.
        RayBox(7603u, new Vector3(4f, 4f, 4f), new Vector3(96.5f, 64.5f, 28f)),
        RayBox(7604u, new Vector3(1f, 1f, 1f), new Vector3(108.5f, 64.5f, 28f)),
        // Two cubes at one place, 12 m apart from where their ray starts: the same
        // point struck on two bodies, which ClosestHits does not collapse.
        RayBox(7607u, new Vector3(1f, 1f, 1f), new Vector3(128.5f, 200.5f, 40f)),
        RayBox(7608u, new Vector3(1f, 1f, 1f), new Vector3(128.5f, 200.5f, 40f)),
        // A cube just inside the clip and a cube just outside it. The region is
        // 256 m and the clip widens it by RayClipMargin 8 m, so a ray along +x is
        // cut at 264: the first is struck, the second is not.
        RayBox(7605u, new Vector3(2f, 2f, 2f), new Vector3(262f, 64.5f, 40f)),
        RayBox(7606u, new Vector3(2f, 2f, 2f), new Vector3(268f, 230.5f, 40f)),
    };

    static readonly RayBudgetCase[] RayDefaultCases =
    {
        // A hit and a miss on the four-argument entry, charged to the script's
        // budget: the slab then the cube, and nothing at all in an empty column.
        RayCase("hit", RayEntry.Script, new Vector3(50.5f, 64.5f, 40f), Vector3.UnitX, 30f, 4),
        RayCase("miss", RayEntry.Script, new Vector3(50.5f, 230.5f, 40f), Vector3.UnitX, 30f, 4),
        // The same two on the five-argument entry, charged to the simulator's: the
        // status is not answerable, so the counters say what happened.
        RayCase("filtered", RayEntry.Filtered, new Vector3(50.5f, 64.5f, 40f), Vector3.UnitX, 30f, 4, RayAllTypes),
        // A cast that starts inside the 4 m cube finds what lies beyond it, on
        // both entries (TreatConvexAsSolid false, RayCasts.cs 300-302), and the
        // control from outside finds the cube and the cube beyond.
        RayCase("inside-script", RayEntry.Script, new Vector3(96.5f, 64.5f, 28f), Vector3.UnitX, 20f, 4),
        RayCase("inside-filtered", RayEntry.Filtered, new Vector3(96.5f, 64.5f, 28f), Vector3.UnitX, 20f, 4, RayAllTypes),
        RayCase("outside-filtered", RayEntry.Filtered, new Vector3(88.5f, 64.5f, 28f), Vector3.UnitX, 25f, 4, RayAllTypes),
        // The backface flag, on an actor ray. Back faces count unless the caller
        // asks to cull them (JoltScene.cs 2321-2323), so a ray that starts inside
        // the slab hits the face it leaves by with the flag clear and nothing with
        // it set; from outside, both hit the near face.
        RayCase("actor-outside", RayEntry.Actor, new Vector3(50.5f, 64.5f, 40f), Vector3.UnitX, 30f, 4,
            RayFilterFlags.nonphysical | RayFilterFlags.BackFaceCull, actor: 7601u),
        RayCase("actor-inside-cull", RayEntry.Actor, new Vector3(64.5f, 64.5f, 40f), Vector3.UnitX, 30f, 4,
            RayFilterFlags.nonphysical | RayFilterFlags.BackFaceCull, actor: 7601u),
        RayCase("actor-inside-backfaces", RayEntry.Actor, new Vector3(64.5f, 64.5f, 40f), Vector3.UnitX, 30f, 4,
            RayFilterFlags.nonphysical, actor: 7601u),
        // A kind the cast does not ask for answers nothing and casts nothing.
        RayCase("actor-kind", RayEntry.Actor, new Vector3(50.5f, 64.5f, 40f), Vector3.UnitX, 30f, 4,
            RayFilterFlags.physical | RayFilterFlags.BackFaceCull, actor: 7601u),
        // The clip: a 500 m ray along +x is cut to the region widened by 8 m, so
        // the cube at 261 is struck and the cube at 267 is not, and a ray that
        // starts outside the widened box and points away from it is not cast at
        // all - which the counters after it show, being unmoved.
        RayCase("clip-in", RayEntry.Script, new Vector3(200f, 64.5f, 40f), Vector3.UnitX, 500f, 4),
        RayCase("clip-out", RayEntry.Script, new Vector3(200f, 230.5f, 40f), Vector3.UnitX, 500f, 4),
        RayCase("clip-away", RayEntry.Script, new Vector3(300f, 64.5f, 40f), Vector3.UnitX, 10f, 4),
        // The same body at the same point: two cubes at one place answer two hits,
        // and a ray straight down through a heightfield vertex, where its triangles
        // meet, answers the one hit ClosestHits keeps (RayCasts.cs 118-124) while
        // reading the clock for each triangle it met. The control at a cell centre
        // strikes one triangle. Both rays go down a column no box stands in, so the
        // ground is the only thing either of them can hit.
        RayCase("coincident-boxes", RayEntry.Script, new Vector3(100.5f, 200.5f, 40f), Vector3.UnitX, 60f, 4),
        RayCase("coincident-terrain", RayEntry.Script, new Vector3(64f, 128f, 60f), new Vector3(0f, 0f, -1f), 60f, 4),
        RayCase("terrain-centre", RayEntry.Script, new Vector3(64.5f, 128.5f, 60f), new Vector3(0f, 0f, -1f), 60f, 4),
        // The layer mask the five-argument entry builds (ToQueryFilter,
        // JoltScene.cs 2485-2494): land alone reaches the heightfield down the
        // column terrain-centre strikes and no box, and flags naming no layer
        // build QueryFilter.None, which CastAll answers before the budget
        // (2421-2422) - so the "hit" case's own ray, with its two boxes in the
        // way, answers nothing and is charged nothing. Last in the run because
        // the counters are cumulative: a case added earlier moves every line
        // after it.
        RayCase("filter-land", RayEntry.Filtered, new Vector3(64.5f, 128.5f, 60f), new Vector3(0f, 0f, -1f), 60f, 4,
            RayFilterFlags.land),
        RayCase("filter-none", RayEntry.Filtered, new Vector3(50.5f, 64.5f, 40f), Vector3.UnitX, 30f, 4),
    };

    // Three boxes in a row for the two spent-budget runs: enough that a cast which
    // runs is a cast with hits, so "no hits" can only mean the budget stopped it.
    static readonly RayBudgetShape[] RayRowShapes =
    {
        RayBox(7621u, new Vector3(0.5f, 0.5f, 0.5f), new Vector3(20f, 128f, RayGround + 1f)),
        RayBox(7622u, new Vector3(0.5f, 0.5f, 0.5f), new Vector3(21f, 128f, RayGround + 1f)),
        RayBox(7623u, new Vector3(0.5f, 0.5f, 0.5f), new Vector3(22f, 128f, RayGround + 1f)),
    };

    static readonly RayBudgetCase[] RayScriptSpentCases =
    {
        // The script's budget is the floor's: the first cast is cut short at the
        // first reading past its allowance and every cast after it is refused
        // without being charged. The simulator's budget is at the ceiling, so the
        // five-argument entry still hits in the same heartbeat.
        RayCase("script-first", RayEntry.Script, new Vector3(10f, 128f, RayGround + 1f), Vector3.UnitX, 300f, 16),
        RayCase("script-second", RayEntry.Script, new Vector3(10f, 128f, RayGround + 1f), Vector3.UnitX, 300f, 16),
        RayCase("script-third", RayEntry.Script, new Vector3(10f, 128f, RayGround + 1f), Vector3.UnitX, 300f, 16),
        RayCase("filtered-first", RayEntry.Filtered, new Vector3(10f, 128f, RayGround + 1f), Vector3.UnitX, 300f, 16, RayAllTypes),
        RayCase("filtered-second", RayEntry.Filtered, new Vector3(10f, 128f, RayGround + 1f), Vector3.UnitX, 300f, 16, RayAllTypes),
    };

    static readonly RayBudgetCase[] RaySimulatorSpentCases =
    {
        // The mirror: the simulator's budget is the floor's, so the five-argument
        // entry gets no hits and no exception, and the script's budget is at the
        // ceiling, so the four-argument entry still hits in the same heartbeat.
        RayCase("filtered-first", RayEntry.Filtered, new Vector3(10f, 128f, RayGround + 1f), Vector3.UnitX, 300f, 16, RayAllTypes),
        RayCase("filtered-second", RayEntry.Filtered, new Vector3(10f, 128f, RayGround + 1f), Vector3.UnitX, 300f, 16, RayAllTypes),
        RayCase("script-first", RayEntry.Script, new Vector3(10f, 128f, RayGround + 1f), Vector3.UnitX, 300f, 16),
        RayCase("script-second", RayEntry.Script, new Vector3(10f, 128f, RayGround + 1f), Vector3.UnitX, 300f, 16),
    };

    static readonly RayBudgetRun[] RayBudgetRuns =
    {
        new RayBudgetRun
        {
            Name = "default", ScriptMs = RayHoldMs, SimulatorMs = RayHoldMs,
            Shapes = RayDefaultShapes, Cases = RayDefaultCases,
        },
        new RayBudgetRun
        {
            Name = "script-spent", ScriptMs = RayEmptyMs, SimulatorMs = RayHoldMs,
            Shapes = RayRowShapes, Cases = RayScriptSpentCases,
        },
        new RayBudgetRun
        {
            Name = "simulator-spent", ScriptMs = RayHoldMs, SimulatorMs = RayEmptyMs,
            Shapes = RayRowShapes, Cases = RaySimulatorSpentCases,
        },
    };

    /// <summary>`(long)Math.Round(ms * 1000.0)` (<c>RayCastAndPushLimitTests.cs</c>
    /// 476): the counters answer milliseconds on the clock's frequency, so this
    /// recovers the whole ticks they charged.</summary>
    static long RayTicks(double milliseconds) => (long)Math.Round(milliseconds * 1000.0);

    static string RayBudgetsText()
    {
        string first = CaptureRayBudgets();
        string second = CaptureRayBudgets();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("ray budget recording differed between two reads");
        return first;
    }

    static string CaptureRayBudgets()
    {
        var text = new StringBuilder("format 1\n");
        text.Append("scenario ray-budgets\n");
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("source JoltScene.cs 2241-2337 2411-2413 2415-2453 2461-2481 JoltPhysicsBackend.RayCasts.cs 44-171 173-385 RayCastTimeExceededException.cs 18-29\n");
        text.Append("clock step ").Append(RayStep.ToString(CultureInfo.InvariantCulture))
            .Append(" frequency ").Append(new StepClock().TimestampFrequency.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("clip margin 8 min_z -128 max_z 10000\n");
        text.Append("terrain ").Append(F(RayGround)).Append('\n');
        foreach (RayBudgetRun run in RayBudgetRuns)
            AppendRayBudgetRun(text, run);
        return text.ToString().Replace("\r\n", "\n");
    }

    static void AppendRayBudgetRun(StringBuilder text, RayBudgetRun run)
    {
        text.Append($"run {run.Name} script_ms {F(run.ScriptMs)} simulator_ms {F(run.SimulatorMs)}\n");
        foreach (RayBudgetShape shape in run.Shapes)
            text.Append($"shape {shape.Local} size {F(shape.Size.X)} {F(shape.Size.Y)} {F(shape.Size.Z)}"
                + $" pos {F(shape.Position.X)} {F(shape.Position.Y)} {F(shape.Position.Z)} physical {(shape.Physical ? 1 : 0)}\n");

        var clock = new StepClock { Step = RayStep };
        var actors = new Dictionary<uint, PhysicsActor>();
        var lines = new List<string>();
        int casts = 0;
        var scenario = new Scenario
        {
            Name = "ray-budgets",
            DefaultDuration = _ => 2f / 11f,
            World = _ => (Enumerable.Repeat(RayGround, 256 * 256).ToArray(), 20f),
            Setup = r =>
            {
                foreach (RayBudgetShape shape in run.Shapes)
                {
                    actors[shape.Local] = r.AddPart(PrimitiveBaseShape.CreateBox(), shape.Size, shape.Position,
                        Quaternion.Identity, shape.Physical, shape.Local);
                }
                // The harness ends a run when the actor it reads leaves the region
                // (Harness.cs 2082), and the clip cases rez their boxes past the
                // 256 m edge on purpose, so the actor is the run's first part, which
                // every run rez's inside.
                r.Actor = actors[run.Shapes[0].Local];
                r.ActorSize = run.Shapes[0].Size;
            },
            Input = r =>
            {
                if (r.Heartbeats != 1)
                    return;
                PhysicsScene scene = r.PhysicsScene;
                if (!scene.SupportsRaycastWorldFiltered())
                    throw new InvalidOperationException("the harness scene does not support filtered rays");
                foreach (RayBudgetCase cast in run.Cases)
                    lines.Add(RayCastLine(r, clock, actors, cast));
                casts = run.Cases.Length;
                lines.Add(RayCounterLine(run.Name + " end", r.Capacity));
            },
        };
        Harness.Run(scenario, new HarnessOptions
        {
            RateHz = 11,
            PhysicsRateHz = 0,
            Duration = 2f / 11f,
            WarmUpStep = false,
            RayCastClock = clock,
            Jolt =
            {
                ["RayCastBudgetMs"] = run.ScriptMs.ToString(CultureInfo.InvariantCulture),
                ["RayCastSimulatorBudgetMs"] = run.SimulatorMs.ToString(CultureInfo.InvariantCulture),
            },
        });
        if (casts != run.Cases.Length)
            throw new InvalidOperationException(run.Name + " cast " + casts.ToString(CultureInfo.InvariantCulture)
                + " of " + run.Cases.Length.ToString(CultureInfo.InvariantCulture));
        foreach (string line in lines)
            text.Append(line).Append('\n');
    }

    /// <summary>One cast and everything it answered, as the recording's lines.</summary>
    static string RayCastLine(Run run, StepClock clock, Dictionary<uint, PhysicsActor> actors, RayBudgetCase cast)
    {
        PhysicsScene scene = run.PhysicsScene;
        // Declared here, not in the condition's `out`: the condition short-circuits
        // for the two world entries, so the compiler cannot see that the part is
        // assigned by the time the actor branch runs.
        PhysicsActor actor = null;
        if (cast.Entry == RayEntry.Actor && !actors.TryGetValue(cast.Actor, out actor))
            throw new InvalidOperationException("no part " + cast.Actor.ToString(CultureInfo.InvariantCulture) + " to cast at");

        // The counters before the cast: which budget it is charged to, and whether
        // a cast reached it at all.
        RayCastBudget chargedTo = cast.Entry == RayEntry.Script ? RayCastBudget.Script : RayCastBudget.Simulator;
        PhysicsCapacityStats before = run.Capacity;
        long castsBefore = Counts(before, chargedTo).casts;
        long ticksBefore = RayTicks(MsTotal(before, chargedTo));
        long readBefore = clock.Now;

        List<ContactResult> hits = new();
        RayCastStatus? thrown = null;
        string message = null;
        switch (cast.Entry)
        {
            case RayEntry.Script:
                try
                {
                    hits = scene.RaycastWorld(cast.Origin, cast.Direction, cast.Length, cast.Count);
                }
                catch (RayCastTimeExceededException exceeded)
                {
                    thrown = exceeded.Status;
                    message = exceeded.Message;
                }
                break;
            case RayEntry.Filtered:
                // The entry answers an object and keeps no status.
                hits = (List<ContactResult>)scene.RaycastWorld(cast.Origin, cast.Direction, cast.Length, cast.Count, cast.Flags);
                break;
            default:
                hits = scene.RaycastActor(actor, cast.Origin, cast.Direction, cast.Length, cast.Count, cast.Flags);
                break;
        }

        long moved = clock.Now - readBefore;
        PhysicsCapacityStats after = run.Capacity;
        long charged = RayTicks(MsTotal(after, chargedTo)) - ticksBefore;
        // A cast the module answered before the backend - a clip that leaves no part
        // of the ray in the region, a kind the caller did not ask for, a part that
        // is gone - reaches no budget, reads no clock and is charged nothing.
        bool reached = Counts(after, chargedTo).casts > castsBefore;
        string status = !reached
            ? "nocast"
            : cast.Entry == RayEntry.Script
                ? (thrown is null ? "ok" : StatusName(thrown.Value))
                : RayStatusOf(before, after, chargedTo);

        // The pinned invariants (RayCastAndPushLimitTests.cs 510-524): a cast that
        // did not run, or that was refused, does not even read the clock and is not
        // charged, and every reading but the last moved the clock inside a cast
        // that ran.
        if (!reached || status == "refused")
        {
            if (moved != 0 || charged != 0)
                throw new InvalidOperationException(cast.Name + " " + status + " cast moved "
                    + moved.ToString(CultureInfo.InvariantCulture) + " ticks and was charged "
                    + charged.ToString(CultureInfo.InvariantCulture));
        }
        else if (moved - RayStep != charged)
        {
            throw new InvalidOperationException(cast.Name + " cast moved " + moved.ToString(CultureInfo.InvariantCulture)
                + " ticks and was charged " + charged.ToString(CultureInfo.InvariantCulture));
        }
        if (message != null && (message.Contains('"') || message.Contains('\\')))
            throw new InvalidOperationException("the exception message cannot be recorded quoted");

        var line = new StringBuilder($"cast {cast.Name} entry {EntryName(cast.Entry)}");
        if (cast.Entry == RayEntry.Actor)
            line.Append(" local ").Append(cast.Actor.ToString(CultureInfo.InvariantCulture));
        line.Append(" origin ").Append(F(cast.Origin.X)).Append(' ').Append(F(cast.Origin.Y)).Append(' ').Append(F(cast.Origin.Z));
        line.Append(" dir ").Append(F(cast.Direction.X)).Append(' ').Append(F(cast.Direction.Y)).Append(' ').Append(F(cast.Direction.Z));
        line.Append(" len ").Append(F(cast.Length));
        line.Append(" count ").Append(cast.Count.ToString(CultureInfo.InvariantCulture));
        line.Append(" flags ").Append(((ushort)cast.Flags).ToString("X4", CultureInfo.InvariantCulture));
        line.Append(" status ").Append(status);
        line.Append(" hits ").Append(hits.Count.ToString(CultureInfo.InvariantCulture));
        line.Append(" charged ").Append(charged.ToString(CultureInfo.InvariantCulture));
        line.Append(" moved ").Append(moved.ToString(CultureInfo.InvariantCulture));
        if (message != null)
            line.Append(" message \"").Append(message).Append('"');
        line.Append('\n');
        foreach (ContactResult hit in hits)
            line.Append(RayHitLine(cast.Name, hit)).Append('\n');
        line.Append(RayCounterLine(cast.Name, after)).Append('\n');
        return line.ToString();
    }

    static string RayHitLine(string name, ContactResult hit)
        => $"hit {name} id {hit.ConsumerID.ToString(CultureInfo.InvariantCulture)}"
            + $" pos {F(hit.Pos.X)} {F(hit.Pos.Y)} {F(hit.Pos.Z)}"
            + $" normal {F(hit.Normal.X)} {F(hit.Normal.Y)} {F(hit.Normal.Z)}"
            + $" depth {F(hit.Depth)}";

    /// <summary>The whole counter set, as the recording's lines: every field
    /// <c>FillRayCastStats</c> (JoltPhysicsBackend.RayCasts.cs 368-377) fills, the
    /// ticks and the milliseconds both.</summary>
    static string RayCounterLine(string name, PhysicsCapacityStats stats)
        => $"counters {name}"
            + $" raycasts {stats.RayCasts.ToString(CultureInfo.InvariantCulture)}"
            + $" refused {stats.RayCastsRefused.ToString(CultureInfo.InvariantCulture)}"
            + $" cutshort {stats.RayCastsCutShort.ToString(CultureInfo.InvariantCulture)}"
            + $" ticks {RayTicks(stats.RayCastMsTotal).ToString(CultureInfo.InvariantCulture)}"
            + $" max_heartbeat_ticks {RayTicks(stats.RayCastMsMaxHeartbeat).ToString(CultureInfo.InvariantCulture)}"
            + $" script {stats.ScriptRayCasts.Casts.ToString(CultureInfo.InvariantCulture)}"
            + $" {stats.ScriptRayCasts.Refused.ToString(CultureInfo.InvariantCulture)}"
            + $" {stats.ScriptRayCasts.CutShort.ToString(CultureInfo.InvariantCulture)}"
            + $" {RayTicks(stats.ScriptRayCasts.MsTotal).ToString(CultureInfo.InvariantCulture)}"
            + $" simulator {stats.SimulatorRayCasts.Casts.ToString(CultureInfo.InvariantCulture)}"
            + $" {stats.SimulatorRayCasts.Refused.ToString(CultureInfo.InvariantCulture)}"
            + $" {stats.SimulatorRayCasts.CutShort.ToString(CultureInfo.InvariantCulture)}"
            + $" {RayTicks(stats.SimulatorRayCasts.MsTotal).ToString(CultureInfo.InvariantCulture)}"
            + $" ms_total {D(stats.RayCastMsTotal)} max_ms {D(stats.RayCastMsMaxHeartbeat)}";

    /// <summary>What the five-argument entry and RaycastActor answered, read off
    /// the counters their status is discarded into: a refusal and a cut short each
    /// move one counter and nothing else (<c>JoltPhysicsBackend.RayCasts.cs</c>
    /// 283-284 and 314-319).</summary>
    static string RayStatusOf(PhysicsCapacityStats before, PhysicsCapacityStats after, RayCastBudget budget)
    {
        (long casts, long refused, long cutShort) = Counts(before, budget);
        (long afterCasts, long afterRefused, long afterCutShort) = Counts(after, budget);
        if (afterRefused > refused)
            return "refused";
        if (afterCutShort > cutShort)
            return "cutshort";
        if (afterCasts == casts)
            throw new InvalidOperationException("no cast reached the budget, so there is no status to read");
        return "ok";
    }

    static (long casts, long refused, long cutShort) Counts(PhysicsCapacityStats stats, RayCastBudget budget)
        => budget == RayCastBudget.Script
            ? (stats.ScriptRayCasts.Casts, stats.ScriptRayCasts.Refused, stats.ScriptRayCasts.CutShort)
            : (stats.SimulatorRayCasts.Casts, stats.SimulatorRayCasts.Refused, stats.SimulatorRayCasts.CutShort);

    static double MsTotal(PhysicsCapacityStats stats, RayCastBudget budget)
        => budget == RayCastBudget.Script ? stats.ScriptRayCasts.MsTotal : stats.SimulatorRayCasts.MsTotal;

    static string EntryName(RayEntry entry) => entry switch
    {
        RayEntry.Script => "script",
        RayEntry.Filtered => "filtered",
        _ => "actor",
    };

    static string StatusName(RayCastStatus status) => status switch
    {
        RayCastStatus.Ok => "ok",
        RayCastStatus.Refused => "refused",
        _ => "cutshort",
    };
}