// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// The untargeted sit ray and its callback statuses (P3.25), on the stock rate
// harness with a clock the recording drives.
//
// Every case runs the pinned module's own entry: JoltScene.SitAvatar
// (JoltScene.cs 2345-2354) under `Util.FireAndForgetMethod = RegressionTest`
// (Util.cs 3364-3368 and 3419-3424: the callback is invoked on the calling
// thread, exceptions rise to the recorder), which runs JoltSitAvatar.Sit
// (JoltSitAvatar.cs 68-348) to its end and hands the answer to the callback
// core passes (PhysicsScene.cs 39, ScenePresence.PhysicsSitResponse
// 3706-3730): the status, the part's id, and the seat offset and orientation
// relative to the part. The gate's own number is recorded too (`rc`), and the
// callback must fire exactly once or the recorder fails.
//
// What Sit answers is what the callback receives, and the response carries the
// hit geometry with it: the offset is the hit's place on the part for every
// status but the ignored ones (118), so a wrong hit — the wrong face, the
// wrong sub-shape of a welded compound, a dropped edge — moves bits the replay
// compares. The ray budget counters say what the computation did between the
// inputs and the answer: the simulator budget's casts, refusals, cut shorts
// and charged ticks per case, and the clock's own movement, on the recording's
// StepClock (RayBudgetsOracle.cs's, 250 ticks a reading). Every ray Sit casts
// is a RaycastActor cast against the part's body alone (JoltScene.cs
// 2293-2337), charged to the simulator's budget (2325), so the counter deltas
// are the case's whole ray stream: a computation that cast the six-ray walk
// where the pin casts one, or a wide-top walk whose zero-direction azimuths
// reach the backend, moves the cast count.
//
// The scene: eight static parts, one per branch of Sit, and two physical
// linksets. The static parts never move, so a case's geometry is its placement
// exactly; the pairs settle under the 45 Hz physics steps and their poses at
// the sit beat are recorded as `state` lines, bit for bit, which is what the
// replay must reach before it casts. Both pairs are linked a heartbeat after
// Setup (the deferred weld, JoltPrim.cs 1991-2056) and settle for the beats
// that follow.
//
// The welded cases are the resolution the actor ray gained in P3.25
// (RaycastActor passes the part's local id as the cast's partUserData,
// JoltScene.cs 2324, and RayCastBounded resolves it to the part's sub-shape
// on the root's compound, JoltPhysicsBackend.RayCasts.cs 254-270): the child
// sits on the root's top, so a cast at the child answers the child's own
// sub-shape and nothing before P3.25 answered it at all, and a cast at the
// root under the child keeps the root's top face where a whole-compound cast
// would answer the child's side. The sphere child's case reads the child's own
// shape kind and size through its cache (SyncFromLink, JoltPrim.cs
// 1521-1546): the seat it answers is hand-computable — the small sphere's
// rule puts it at (0.35, 0, 0.95) under the identity.
//
// The lines: `shape` places a part as Setup leaves it; `link` and `remove`
// are the membership changes at the heartbeat that makes them; `state` is one
// physical part's pose and velocities at the sit beat; `case` is one Sit
// call's inputs; `reply` is its answer — the gate's number, the callback's
// count, the status, the part id and the offset and orientation as float
// bits; `counters` is the simulator budget's deltas across the case, the
// script budget's cast count (always zero: Sit never charges it) and the
// clock's movement. Two reads must match. It writes
// fixtures/jolt-record/sit-ray.txt. The pinned checkout is not modified.

using System.Globalization;
using System.Text;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Region.PhysicsModules.Jolt;
using OpenSim.Region.PhysicsModules.Jolt.Backend;
using OpenSim.Region.PhysicsModules.Jolt.Harness;
using OpenSim.Region.PhysicsModules.SharedBase;

namespace Ferroan.JoltConfigOracle;

static partial class RecordOracle
{
    /// <summary>Heartbeats run before the sit cases: the pairs link at beat 1
    /// and settle through beat 7, so the cases at beat 8 meet welded, resting
    /// linksets.</summary>
    const int SitBeats = 8;
    const int SitLinkBeat = 1;

    // The parts. Every static one is where its `shape` line places it; the
    // two pairs are physical boxes resting on the terrain at 25 m and a
    // sphere resting on the second root.
    const uint SitSlab = 7701;        // 4 x 4 x 0.5, the wide top
    const uint SitBox = 7702;         // 1 x 1 x 1, the box's four faces
    const uint SitSmallSphere = 7703; // r 0.25, under the sphere rule's 0.4
    const uint SitLowSphere = 7704;   // r 0.6, the projection branch
    const uint SitWideSphere = 7705;  // r 1.0, over the 0.8 wide-top rule
    const uint SitTilt = 7706;        // turned 45 deg about X: a face between
                                      // 0.5 and 0.866 of upright
    const uint SitTall = 7707;        // 1 x 1 x 3, the side walk's box
    const uint SitGone = 7708;        // removed before its case
    const uint SitWeldRoot = 7709;    // the physical pair's root
    const uint SitWeldChild = 7710;   // on the root's top
    const uint SitBallRoot = 7711;    // the sphere pair's root
    const uint SitBallChild = 7712;   // the r 0.3 sphere on it

    const float SitRestitution = 0.5f; // the wood material AsSimulatorAdds sets

    /// <summary>Core's sit offset, `ScenePresence.PhysicsSit` (3684):
    /// (0.35, 0, 0.65). Every case passes it; the recording carries it per
    /// case so the replay hands the same bits.</summary>
    static readonly Vector3 SitCoreAvOffset = new(0.35f, 0f, 0.65f);

    static readonly Vector3 SitSlabAt = new(64.5f, 64.5f, 40f);
    static readonly Vector3 SitBoxAt = new(96.5f, 64.5f, 40f);
    static readonly Vector3 SitSmallAt = new(128.5f, 64.5f, 40f);
    static readonly Vector3 SitLowAt = new(64.5f, 128.5f, 40f);
    static readonly Vector3 SitWideAt = new(128.5f, 128.5f, 40f);
    static readonly Vector3 SitTiltAt = new(192.5f, 64.5f, 40f);
    static readonly Vector3 SitTallAt = new(192.5f, 128.5f, 40f);
    static readonly Vector3 SitGoneAt = new(224.5f, 224.5f, 40f);
    static readonly Vector3 SitWeldRootAt = new(224.5f, 64.5f, 25.5f);
    static readonly Vector3 SitWeldChildAt = new(224.5f, 64.5f, 26.5f);
    static readonly Vector3 SitBallRootAt = new(224.5f, 128.5f, 25.5f);
    static readonly Vector3 SitBallChildAt = new(224.5f, 128.5f, 26.3f);

    static readonly Vector3 SitBoxSize = new(1f, 1f, 1f);
    static readonly Vector3 SitSlabSize = new(4f, 4f, 0.5f);
    static readonly Vector3 SitTallSize = new(1f, 1f, 3f);
    static readonly Vector3 SitSmallSize = new(0.5f, 0.5f, 0.5f);
    static readonly Vector3 SitLowSize = new(1.2f, 1.2f, 1.2f);
    static readonly Vector3 SitWideSize = new(2f, 2f, 2f);
    static readonly Vector3 SitBallSize = new(0.6f, 0.6f, 0.6f);

    /// <summary>The tilt: +45 deg about X, so its top face's normal is
    /// (0, -sin 45, cos 45), 0.707 of upright — below the wide top's 0.866
    /// and above the edge walk's 0.5, the band that takes neither branch.</summary>
    static readonly Quaternion SitTiltTurn =
        Quaternion.CreateFromAxisAngle(new Vector3(1f, 0f, 0f), MathF.PI / 4f);

    /// <summary>The low sphere's click direction: down and south at 30 deg
    /// from straight down, so the seat's `off.Z` lands under the rule's 0.4
    /// and the projection branch runs.</summary>
    static readonly Vector3 SitLowDir = new(0f, -0.5f, -MathF.Sqrt(0.75f));
    static readonly Vector3 SitLowClick = SitLowAt + SitLowDir * 0.6f;
    static readonly Vector3 SitLowCamera = SitLowAt + SitLowDir * 2.6f;

    /// <summary>The wide sphere's mid click: 45 deg off the top, `off.Z`
    /// 0.707 — over the 0.4 of the projection branch and under the 0.8 of the
    /// wide top's, so the seat comes straight off the click.</summary>
    static readonly Vector3 SitWideMidDir = new(MathF.Sqrt(0.5f), 0f, MathF.Sqrt(0.5f));
    static readonly Vector3 SitWideMidClick = SitWideAt + SitWideMidDir;
    static readonly Vector3 SitWideMidCamera = SitWideAt + SitWideMidDir * 4f;

    /// <summary>The tilted box's top-face centre and its normal there.</summary>
    static readonly Vector3 SitTiltClick = SitTiltAt + new Vector3(0f, 0f, 0.5f) * SitTiltTurn;
    static readonly Vector3 SitTiltNormal = new Vector3(0f, 0f, 1f) * SitTiltTurn;
    static readonly Vector3 SitTiltCamera = SitTiltClick + SitTiltNormal * 2f;

    sealed class SitPartSpec
    {
        public uint Local;
        public bool Sphere;
        public Vector3 Size;
        public Vector3 Position;
        public Quaternion Rotation = Quaternion.Identity;
        public bool Physical;
        /// <summary>The linkset root this part joins; its own local when lone.</summary>
        public uint Link;
    }

    // Root before child, in link order. The pairs are placed resting: the
    // child's base on the root's top, the sphere's base on its root's.
    static readonly SitPartSpec[] SitParts =
    {
        new() { Local = SitSlab, Size = SitSlabSize, Position = SitSlabAt, Link = SitSlab },
        new() { Local = SitBox, Size = SitBoxSize, Position = SitBoxAt, Link = SitBox },
        new() { Local = SitSmallSphere, Sphere = true, Size = SitSmallSize, Position = SitSmallAt, Link = SitSmallSphere },
        new() { Local = SitLowSphere, Sphere = true, Size = SitLowSize, Position = SitLowAt, Link = SitLowSphere },
        new() { Local = SitWideSphere, Sphere = true, Size = SitWideSize, Position = SitWideAt, Link = SitWideSphere },
        new() { Local = SitTilt, Size = SitBoxSize, Position = SitTiltAt, Rotation = SitTiltTurn, Link = SitTilt },
        new() { Local = SitTall, Size = SitTallSize, Position = SitTallAt, Link = SitTall },
        new() { Local = SitGone, Size = SitBoxSize, Position = SitGoneAt, Link = SitGone },
        new() { Local = SitWeldRoot, Size = SitBoxSize, Position = SitWeldRootAt, Physical = true, Link = SitWeldRoot },
        new() { Local = SitWeldChild, Size = SitBoxSize, Position = SitWeldChildAt, Physical = true, Link = SitWeldRoot },
        new() { Local = SitBallRoot, Size = SitBoxSize, Position = SitBallRootAt, Physical = true, Link = SitBallRoot },
        new() { Local = SitBallChild, Sphere = true, Size = SitBallSize, Position = SitBallChildAt, Physical = true, Link = SitBallRoot },
    };

    sealed class SitCase
    {
        public string Name;
        /// <summary>The part the sit runs at; 0 is the null actor.</summary>
        public uint Actor;
        /// <summary>`AbsolutePosition`. Sit never reads it (the parameter is
        /// unread in ubODE's original as well); the recording carries the part
        /// position and the replay hands the same bits.</summary>
        public Vector3 AvPos;
        public Vector3 Camera;
        /// <summary>The clicked point on the part, relative to it (Sit adds
        /// `geopos` back to it, 85).</summary>
        public Vector3 Offset;
        public Vector3 AvOffset;
    }

    /// <summary>One case: the camera, the clicked point on the part at
    /// `at`, and the part the run is at.</summary>
    static SitCase Sit(string name, uint actor, Vector3 at, Vector3 camera, Vector3 click)
        => new SitCase
        {
            Name = name,
            Actor = actor,
            AvPos = at,
            Camera = camera,
            Offset = click - at,
            AvOffset = SitCoreAvOffset,
        };

    static readonly SitCase[] SitCases =
    {
        // The wide top: the click at the slab's top centre, its edges two
        // metres out of the walk's one-metre reach, answers status 3.
        Sit("slab-top-center", SitSlab, SitSlabAt, new Vector3(68.5f, 60.5f, 42.5f),
            new Vector3(64.5f, 64.5f, 40.25f)),
        // The box's top, 0.4 m from its +x edge: the walk finds that face at
        // 0.1 m and seats off it, inside the 0.2 m of the early break.
        Sit("box-top-edge", SitBox, SitBoxAt, new Vector3(94.5f, 64.5f, 42.5f),
            new Vector3(96.9f, 64.5f, 40.5f)),
        // The box's side: the face is vertical, the walk's pivot steps inside
        // the box and its rays go up the face, out through the top.
        Sit("box-side-walk", SitBox, SitBoxAt, new Vector3(93f, 64.5f, 40.3f),
            new Vector3(96f, 64.5f, 40f)),
        // The box's underside: the face points down, no surface.
        Sit("box-underside", SitBox, SitBoxAt, new Vector3(96.5f, 64.5f, 37f),
            new Vector3(96.5f, 64.5f, 39.5f)),
        // The camera inside the box, the click on its top face: the
        // fundamental ray leaves by the top, and the walk's azimuths are the
        // zero direction from the click's own point, so RaycastActor answers
        // them without casting and the case runs on one cast.
        Sit("camera-inside", SitBox, SitBoxAt, new Vector3(96.5f, 64.5f, 40f),
            new Vector3(96.5f, 64.5f, 40.5f)),
        // The small sphere (r 0.25 under the rule's 0.4): the seat is
        // straight up at the radius, (0.35, 0, 0.9) with the identity.
        Sit("sphere-small", SitSmallSphere, SitSmallAt, new Vector3(131.5f, 64.5f, 40f),
            new Vector3(128.75f, 64.5f, 40f)),
        // The low sphere's click: the projection branch, the seat out at
        // z 0.4 and the yaw off the projected x and y.
        Sit("sphere-low-projection", SitLowSphere, SitLowAt, SitLowCamera, SitLowClick),
        // The wide sphere clicked at its top: `off.Z` over 0.8 of the radius,
        // status 3, the avatar's offset mirrored and raised.
        Sit("sphere-wide-top", SitWideSphere, SitWideAt, new Vector3(128.5f, 128.5f, 44f),
            new Vector3(128.5f, 128.5f, 41f)),
        // The wide sphere clicked at 45 deg: over the projection's 0.4 and
        // under the wide top's 0.8, the seat comes straight off the click.
        Sit("sphere-mid", SitWideSphere, SitWideAt, SitWideMidCamera, SitWideMidClick),
        // The tilted box's face between the two branches: neither the walk
        // nor the wide top runs, and the seat comes off the click's own
        // normal and the click ray.
        Sit("tilt-45", SitTilt, SitTiltAt, SitTiltCamera, SitTiltClick),
        // The tall box's side: the same up-the-face walk as the box's, over
        // a face three metres tall.
        Sit("tall-side-walk", SitTall, SitTallAt, new Vector3(189f, 128.5f, 40.3f),
            new Vector3(192f, 128.5f, 40f)),
        // The camera exactly at the clicked point: the ray is degenerate and
        // the sit is ignored, without a cast.
        Sit("degenerate-ray", SitSlab, SitSlabAt, new Vector3(64.5f, 64.8f, 40.25f),
            new Vector3(64.5f, 64.8f, 40.25f)),
        // The click aimed at empty sky above the slab's column: the
        // fundamental ray misses and the sit fails so the user can try
        // another spot (102-114).
        Sit("miss", SitSlab, SitSlabAt, new Vector3(64.5f, 64.5f, 45f),
            new Vector3(64.5f, 264.5f, 45f)),
        // The welded pair. The child's top: the cast at the child answers the
        // child's own sub-shape on the root's compound — nothing answered it
        // before the resolution landed.
        Sit("weld-child-top", SitWeldChild, SitWeldChildAt, new Vector3(226.5f, 64.5f, 28f),
            new Vector3(224.5f, 64.5f, 27f)),
        // The root's top under the child: the cast at the root keeps the
        // root's top face, where a whole-compound cast would answer the
        // child's +x side first.
        Sit("weld-root-covered", SitWeldRoot, SitWeldRootAt, new Vector3(226.5f, 64.5f, 28f),
            new Vector3(224.5f, 64.5f, 26f)),
        // The sphere child: its own shape kind and size through its cache,
        // and the small sphere's rule to a hand-computable seat.
        Sit("weld-sphere-top", SitBallChild, SitBallChildAt, new Vector3(224.5f, 128.5f, 28.6f),
            new Vector3(224.5f, 128.5f, 26.6f)),
        // The removed part: ignored with its own local id, without a cast.
        Sit("removed", SitGone, SitGoneAt, new Vector3(221f, 224.5f, 40.3f),
            new Vector3(224f, 224.5f, 40f)),
        // The null actor: ignored with local id 0, without a cast.
        Sit("null-actor", 0, SitSlabAt, new Vector3(64.5f, 64.5f, 45f),
            new Vector3(64.5f, 64.5f, 40.25f)),
    };

    static string SitRayText()
    {
        string first = CaptureSitRay();
        string second = CaptureSitRay();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("sit ray recording differed between two reads");
        return first;
    }

    static string CaptureSitRay()
    {
        var states = new List<string>();
        var links = new List<string>();
        var lines = new List<string>();
        var actors = new Dictionary<uint, PhysicsActor>();
        int cases = 0;

        var scenario = new Scenario
        {
            Name = "sit-ray",
            DefaultDuration = _ => (SitBeats + 3) / 11f,
            World = _ => (Enumerable.Repeat(RayGround, 256 * 256).ToArray(), 20f),
            Setup = r =>
            {
                foreach (SitPartSpec part in SitParts)
                {
                    PrimitiveBaseShape shape = part.Sphere
                        ? PrimitiveBaseShape.CreateSphere()
                        : PrimitiveBaseShape.CreateBox();
                    // The pairs join at SitLinkBeat, as core adds each part and
                    // links the group after; Setup places every part alone.
                    actors[part.Local] = r.AddPart(shape, part.Size, part.Position, part.Rotation,
                        part.Physical, part.Local, null, 1000f);
                }
                // The harness ends a run when the actor it reads leaves the
                // region (Harness.cs 2082); the box stands well inside it.
                r.Actor = actors[SitBox];
                r.ActorSize = SitBoxSize;
            },
            Input = r =>
            {
                int beat = r.Heartbeats;
                if (beat == SitLinkBeat)
                {
                    links.Add($"link {beat} {SitWeldChild} {SitWeldRoot}");
                    actors[SitWeldChild].link(actors[SitWeldRoot]);
                    links.Add($"link {beat} {SitBallChild} {SitBallRoot}");
                    actors[SitBallChild].link(actors[SitBallRoot]);
                    return;
                }
                if (beat != SitBeats)
                    return;

                PhysicsScene scene = r.PhysicsScene;
                if (!scene.SupportsRaycastWorldFiltered())
                    throw new InvalidOperationException("the harness scene does not support rays");

                // The pairs' poses at the sit beat, on their bits: what the
                // replay must reach before it casts.
                foreach (uint local in new[] { SitWeldRoot, SitWeldChild, SitBallRoot, SitBallChild })
                {
                    PhysicsActor part = actors[local];
                    Vector3 position = part.Position;
                    Quaternion orientation = part.Orientation;
                    Vector3 velocity = part.Velocity;
                    Vector3 spin = part.RotationalVelocity;
                    states.Add($"state {beat} {local}"
                        + $" pos {F(position.X)} {F(position.Y)} {F(position.Z)}"
                        + $" rot {F(orientation.X)} {F(orientation.Y)} {F(orientation.Z)} {F(orientation.W)}"
                        + $" vel {F(velocity.X)} {F(velocity.Y)} {F(velocity.Z)}"
                        + $" ang {F(spin.X)} {F(spin.Y)} {F(spin.Z)}");
                }

                // The removed part goes before its case, as core's RemovePrim
                // does (JoltScene.cs 1134-1142): the actor is destroyed and
                // out of the scene's list, and Sit's first check ignores it.
                lines.Add($"remove {beat} {SitGone}");
                scene.RemovePrim(actors[SitGone]);

                // SitAvatar hands Sit to Util.FireAndForget (JoltScene.cs
                // 2349-2353); the regression-test method runs it on this
                // thread and lets its exceptions rise (Util.cs 3364-3368).
                OpenSim.Framework.FireAndForgetMethod saved = Util.FireAndForgetMethod;
                Util.FireAndForgetMethod = OpenSim.Framework.FireAndForgetMethod.RegressionTest;
                try
                {
                    foreach (SitCase sit in SitCases)
                        lines.Add(SitLine(r, scene, actors, sit));
                    cases = SitCases.Length;
                }
                finally
                {
                    Util.FireAndForgetMethod = saved;
                }
            },
        };
        var clock = new StepClock { Step = RayStep };
        Harness.Run(scenario, new HarnessOptions
        {
            RateHz = 11,
            PhysicsRateHz = 45,
            Duration = (SitBeats + 3) / 11f,
            WarmUpStep = false,
            RayCastClock = clock,
            Jolt =
            {
                // The gate SitAvatar answers 0 for; the recording runs with it
                // on, as the default has it (JoltConfig.cs 152).
                ["PhysicsSit"] = "true",
                ["RayCastBudgetMs"] = RayHoldMs.ToString(CultureInfo.InvariantCulture),
                ["RayCastSimulatorBudgetMs"] = RayHoldMs.ToString(CultureInfo.InvariantCulture),
            },
        });
        if (cases != SitCases.Length)
            throw new InvalidOperationException("sit-ray ran " + cases.ToString(CultureInfo.InvariantCulture)
                + " of " + SitCases.Length.ToString(CultureInfo.InvariantCulture) + " cases");

        var text = new StringBuilder("format 1\n");
        text.Append("scenario sit-ray\n");
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("source JoltSitAvatar.cs 39-348 JoltScene.cs 1242-1247 2293-2337 2345-2354"
            + " PhysicsScene.cs 39 45-72 80-86 ScenePresence.cs 3663-3688 3706-3730"
            + " JoltPrim.cs 156-178 394-427 1046-1075 1521-1546 2099"
            + " JoltPhysicsBackend.RayCasts.cs 62-153 236-341\n");
        text.Append("terrain ").Append(F(RayGround)).Append('\n');
        text.Append("rate_hz 11\n");
        text.Append("physics_rate_hz 45\n");
        text.Append("heartbeats ").Append(SitBeats.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("sit_beat ").Append(SitBeats.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("clock step ").Append(RayStep.ToString(CultureInfo.InvariantCulture))
            .Append(" frequency ").Append(new StepClock().TimestampFrequency.ToString(CultureInfo.InvariantCulture)).Append('\n');
        foreach (SitPartSpec part in SitParts)
            text.Append($"shape {part.Local} kind {(part.Sphere ? "sphere" : "box")}"
                + $" size {F(part.Size.X)} {F(part.Size.Y)} {F(part.Size.Z)}"
                + $" pos {F(part.Position.X)} {F(part.Position.Y)} {F(part.Position.Z)}"
                + $" rot {F(part.Rotation.X)} {F(part.Rotation.Y)} {F(part.Rotation.Z)} {F(part.Rotation.W)}"
                + $" physical {(part.Physical ? 1 : 0)} link {part.Link}"
                + $" density {F(1000f)} restitution {F(SitRestitution)}\n");
        // In the order the run made them: the links, the pairs' poses at the
        // sit beat, then the removal and the cases.
        foreach (string link in links)
            text.Append(link).Append('\n');
        foreach (string state in states)
            text.Append(state).Append('\n');
        foreach (string line in lines)
            text.Append(line).Append('\n');
        return text.ToString().Replace("\r\n", "\n");
    }

    /// <summary>One Sit call: its inputs, the answer its callback received,
    /// the gate's number, and the budget deltas the computation left.</summary>
    static string SitLine(Run run, PhysicsScene scene, Dictionary<uint, PhysicsActor> actors, SitCase sit)
    {
        PhysicsActor actor = null;
        if (sit.Actor != 0 && !actors.TryGetValue(sit.Actor, out actor))
            throw new InvalidOperationException("no part " + sit.Actor.ToString(CultureInfo.InvariantCulture) + " to sit on");

        PhysicsCapacityStats before = run.Capacity;
        long castsBefore = Counts(before, RayCastBudget.Simulator).casts;
        long refusedBefore = Counts(before, RayCastBudget.Simulator).refused;
        long cutBefore = Counts(before, RayCastBudget.Simulator).cutShort;
        long ticksBefore = RayTicks(MsTotal(before, RayCastBudget.Simulator));
        long scriptBefore = before.ScriptRayCasts.Casts;

        int status = int.MinValue;
        uint partId = 0;
        Vector3 offset = default;
        Quaternion orientation = default;
        int calls = 0;
        void Callback(int s, uint pid, Vector3 off, Quaternion ori)
        {
            calls++;
            status = s;
            partId = pid;
            offset = off;
            orientation = ori;
        }

        var stepClock = (StepClock)run.Options.RayCastClock;
        long readBefore = stepClock.Now;
        int rc = scene.SitAvatar(actor, sit.AvPos, sit.Camera, sit.Offset, sit.AvOffset, Callback);
        PhysicsCapacityStats after = run.Capacity;
        long moved = stepClock.Now - readBefore;

        // The gate is on and the answer is the callback's: anything else means
        // the run did not do what the recording claims.
        if (calls != 1)
            throw new InvalidOperationException(sit.Name + " called back " + calls.ToString(CultureInfo.InvariantCulture) + " times");
        if (rc != 1)
            throw new InvalidOperationException(sit.Name + " SitAvatar answered " + rc.ToString(CultureInfo.InvariantCulture)
                + " with the gate on");
        long casts = Counts(after, RayCastBudget.Simulator).casts - castsBefore;
        long refused = Counts(after, RayCastBudget.Simulator).refused - refusedBefore;
        long cutShort = Counts(after, RayCastBudget.Simulator).cutShort - cutBefore;
        long ticks = RayTicks(MsTotal(after, RayCastBudget.Simulator)) - ticksBefore;
        long scriptCasts = after.ScriptRayCasts.Casts - scriptBefore;
        if (refused != 0 || cutShort != 0)
            throw new InvalidOperationException(sit.Name + " was refused " + refused.ToString(CultureInfo.InvariantCulture)
                + " and cut short " + cutShort.ToString(CultureInfo.InvariantCulture) + " at the held budget");
        if (scriptCasts != 0)
            throw new InvalidOperationException(sit.Name + " charged the script's budget "
                + scriptCasts.ToString(CultureInfo.InvariantCulture) + " times");

        var line = new StringBuilder($"case {sit.Name} actor {sit.Actor.ToString(CultureInfo.InvariantCulture)}");
        line.Append(" avpos ").Append(F(sit.AvPos.X)).Append(' ').Append(F(sit.AvPos.Y)).Append(' ').Append(F(sit.AvPos.Z));
        line.Append(" camera ").Append(F(sit.Camera.X)).Append(' ').Append(F(sit.Camera.Y)).Append(' ').Append(F(sit.Camera.Z));
        line.Append(" offset ").Append(F(sit.Offset.X)).Append(' ').Append(F(sit.Offset.Y)).Append(' ').Append(F(sit.Offset.Z));
        line.Append(" avoffset ").Append(F(sit.AvOffset.X)).Append(' ').Append(F(sit.AvOffset.Y)).Append(' ').Append(F(sit.AvOffset.Z));
        line.Append('\n');
        line.Append($"reply {sit.Name} rc ").Append(rc.ToString(CultureInfo.InvariantCulture))
            .Append(" calls ").Append(calls.ToString(CultureInfo.InvariantCulture));
        line.Append(" status ").Append(status.ToString(CultureInfo.InvariantCulture));
        line.Append(" part ").Append(partId.ToString(CultureInfo.InvariantCulture));
        line.Append(" offset ").Append(F(offset.X)).Append(' ').Append(F(offset.Y)).Append(' ').Append(F(offset.Z));
        line.Append(" rot ").Append(F(orientation.X)).Append(' ').Append(F(orientation.Y))
            .Append(' ').Append(F(orientation.Z)).Append(' ').Append(F(orientation.W));
        line.Append('\n');
        line.Append($"counters {sit.Name} sim ").Append(casts.ToString(CultureInfo.InvariantCulture))
            .Append(' ').Append(refused.ToString(CultureInfo.InvariantCulture))
            .Append(' ').Append(cutShort.ToString(CultureInfo.InvariantCulture))
            .Append(' ').Append(ticks.ToString(CultureInfo.InvariantCulture));
        line.Append(" script ").Append(scriptCasts.ToString(CultureInfo.InvariantCulture));
        line.Append(" moved ").Append(moved.ToString(CultureInfo.InvariantCulture));
        return line.ToString();
    }
}