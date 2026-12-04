// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// Viewer camera rays cast against live bodies on the stock rate-0 harness.
// Setup places two static boxes, a static sphere and 32 coincident static
// boxes over flat terrain. The second input queues each ray through
// JoltScene.RaycastWorld (2681-2690), and the next Simulate answers them in
// DrainCameraRays (2693-2705) through AnswerCameraRay (2707-2724): CastAll
// (2415-2448) with RayCastMaxHits and the AllPrims filter, then the closest
// hit. Two reads must match.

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
    // Pin9 answers queued camera rays until [Jolt] CameraRayBudgetMs of wall
    // time has passed, read after each callback, and leaves the rest for the
    // next Simulate (JoltScene.cs 2693-2705). A slow callback or a busy
    // machine would then move the rest of a round to a later heartbeat, where
    // a falling body has moved. The recordings raise the scene's budget to an
    // hour, past anything a run takes, so every ray queued before a Simulate
    // is answered in it whatever the wall time; the production default (30
    // ms) and its rollover are unchanged. Each scenario also checks, in the
    // heartbeat after it queues, that every ray was answered, so a recording
    // never holds a late answer.
    const float RecordingCameraBudgetMs = 3_600_000f;

    static void HoldCameraBudget(PhysicsScene scene)
    {
        if (scene is not JoltScene jolt)
            throw new InvalidOperationException("the harness scene is not a JoltScene");
        object config = typeof(JoltScene).GetField("_joltConfig", BindingFlags.Instance | BindingFlags.NonPublic)?.GetValue(jolt)
            ?? throw new InvalidOperationException("JoltScene has no config");
        FieldInfo budget = config.GetType().GetField("CameraRayBudgetMs")
            ?? throw new InvalidOperationException("JoltConfig has no CameraRayBudgetMs");
        budget.SetValue(config, RecordingCameraBudgetMs);
    }

    static void RequireAnswered(List<string> replies, int rays)
    {
        if (replies.Count != rays)
            throw new InvalidOperationException($"{rays - replies.Count} camera rays were not answered in the Simulate after they were queued");
    }

    // The last 32 are the same static box at one place: the "tie" ray meets
    // them all at one fraction, so SortByFraction's unstable Span.Sort
    // (JoltPhysicsBackend.RayCasts.cs 323-325 and 365-366) picks the part.
    static readonly (string Kind, uint Local, Vector3 Size, Vector3 Position)[] CameraShapes =
        new[]
        {
            ("box", 7201u, new Vector3(1f, 1f, 1f), new Vector3(64.5f, 64.5f, 40f)),
            ("box", 7202u, new Vector3(1f, 1f, 1f), new Vector3(64.5f, 64.5f, 36f)),
            ("sphere", 7203u, new Vector3(2f, 2f, 2f), new Vector3(96f, 96f, 30f)),
        }
        .Concat(Enumerable.Range(0, 32).Select(i => ("box", 8200u + (uint)i, new Vector3(1f, 1f, 1f), new Vector3(200.5f, 200.5f, 40f))))
        .ToArray();

    static readonly (string Name, Vector3 Origin, Vector3 Direction, float Length)[] CameraRays =
    {
        ("above", new Vector3(64.5f, 64.5f, 50f), new Vector3(0f, 0f, -1f), 30f),
        ("inside", new Vector3(64.5f, 64.5f, 40f), new Vector3(0f, 0f, -1f), 30f),
        ("unnormalized", new Vector3(64.5f, 64.5f, 50f), new Vector3(0f, 0f, -4f), 30f),
        ("terrain", new Vector3(128f, 128f, 50f), new Vector3(0f, 0f, -1f), 40f),
        ("short", new Vector3(64.5f, 64.5f, 50f), new Vector3(0f, 0f, -1f), 5f),
        ("clipped", new Vector3(-20f, 64.5f, 40f), new Vector3(1f, 0f, 0f), 100f),
        ("oblique", new Vector3(86f, 95.3f, 31.7f), new Vector3(1f, 0.07f, -0.17f), 20f),
        ("zero", new Vector3(64.5f, 64.5f, 50f), new Vector3(0f, 0f, 0f), 30f),
        ("tie", new Vector3(200.5f, 200.5f, 50f), new Vector3(0f, 0f, -1f), 30f),
    };

    static string CameraCastText()
    {
        string first = CaptureCameraCast();
        string second = CaptureCameraCast();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("camera cast recording differed between two reads");
        return first;
    }

    static string CaptureCameraCast()
    {
        var text = new StringBuilder("format 1\n");
        text.Append("scenario camera-cast\n");
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("source JoltScene.cs 2681-2724 2415-2448 2460-2481\n");
        text.Append("backend JoltPhysicsBackend.RayCasts.cs 222-341\n");
        MethodInfo toQuery = typeof(JoltScene).GetMethod("ToQueryFilter", BindingFlags.NonPublic | BindingFlags.Static)
            ?? throw new InvalidOperationException("ToQueryFilter was not found");
        object filter = toQuery.Invoke(null, new object[] { RayFilterFlags.AllPrims })
            ?? throw new InvalidOperationException("ToQueryFilter returned null");
        text.Append("filter_bits ").Append(Convert.ToUInt32(filter)).Append('\n');
        text.Append("terrain 41C80000\n");
        foreach (var shape in CameraShapes)
            text.Append($"shape {shape.Kind} {shape.Local} size {F(shape.Size.X)} {F(shape.Size.Y)} {F(shape.Size.Z)} pos {F(shape.Position.X)} {F(shape.Position.Y)} {F(shape.Position.Z)}\n");
        var replies = new List<string>();
        bool supported = false;
        var scenario = new Scenario
        {
            Name = "camera-cast", DefaultDuration = _ => 3f / 11f,
            World = _ => (Enumerable.Repeat(25f, 256 * 256).ToArray(), 20f),
            Setup = run =>
            {
                HoldCameraBudget(run.PhysicsScene);
                foreach (var shape in CameraShapes)
                {
                    PrimitiveBaseShape prim = shape.Kind == "box" ? PrimitiveBaseShape.CreateBox() : PrimitiveBaseShape.CreateSphere();
                    run.Actor = run.AddPart(prim, shape.Size, shape.Position, Quaternion.Identity, false, shape.Local);
                }
                run.ActorSize = new Vector3(1f);
            },
            Input = run =>
            {
                if (run.Heartbeats == 2) RequireAnswered(replies, CameraRays.Length);
                if (run.Heartbeats != 1) return;
                PhysicsScene scene = run.PhysicsScene;
                supported = scene.SupportsRayCast();
                foreach (var ray in CameraRays)
                {
                    string name = ray.Name;
                    scene.RaycastWorld(ray.Origin, ray.Direction, ray.Length, (hit, pos, local, depth, normal) =>
                        replies.Add($"reply {name} hit {(hit ? 1 : 0)} pos {F(pos.X)} {F(pos.Y)} {F(pos.Z)} id {local} depth {F(depth)} normal {F(normal.X)} {F(normal.Y)} {F(normal.Z)}"));
                }
                if (replies.Count != 0)
                    throw new InvalidOperationException("a camera ray was answered before the next simulate");
            }
        };
        Harness.Run(scenario, new HarnessOptions { RateHz = 11, PhysicsRateHz = 0, Duration = 3f / 11f, WarmUpStep = false });
        if (!supported)
            throw new InvalidOperationException("the harness scene does not support camera rays");
        if (replies.Count != CameraRays.Length)
            throw new InvalidOperationException("camera replies " + replies.Count);
        foreach (var ray in CameraRays)
            text.Append($"ray {ray.Name} origin {F(ray.Origin.X)} {F(ray.Origin.Y)} {F(ray.Origin.Z)} dir {F(ray.Direction.X)} {F(ray.Direction.Y)} {F(ray.Direction.Z)} len {F(ray.Length)}\n");
        foreach (string reply in replies)
            text.Append(reply).Append('\n');
        return text.ToString().Replace("\r\n", "\n");
    }

    // Restored prims the fast path does not take, with the region's mesher
    // (Harness.cs 1886-1888). CookPrimShape (JoltScene.cs 1217-1290) sends a
    // hollow part to CookMeshShapeCore (1546-1700): a static part is the
    // mesher's triangle mesh, a physical one of shape type PRIM its convex
    // cells, a CONVEX one a single hull, and a part under 0.2 m on every side
    // the mesher's eight-corner box. A sculpt whose map was never fetched is
    // its bounding box. A half-circle on a straight path is the mesher's half
    // cylinder (Meshmerizer.cs 852-864): ExtrudePrimShape gives it the
    // circle's sides and the upper half of the cut range. The physical box
    // has buoyancy 1, so it holds its place. Each part gets a ray from the
    // side, one down its middle and one down 0.4 m east of it; the half
    // cylinder also gets one down 0.1 m north-east of its axis, over the cut
    // half, and one 0.4 m south of that, over the solid half. Two reads must
    // match.
    static readonly (string Kind, uint Local, Vector3 Size, Vector3 Position, bool Physical, byte ShapeType)[] MesherShapes =
    {
        ("hollow-box", 7301u, new Vector3(1f), new Vector3(64.5f, 160.5f, 40f), false, (byte)PhysShapeType.prim),
        ("hollow-box", 7302u, new Vector3(1f), new Vector3(80.5f, 160.5f, 40f), true, (byte)PhysShapeType.prim),
        ("hollow-box", 7303u, new Vector3(1f), new Vector3(96.5f, 160.5f, 40f), false, (byte)PhysShapeType.convex),
        ("sculpt", 7304u, new Vector3(1f), new Vector3(112.5f, 160.5f, 40f), false, (byte)PhysShapeType.prim),
        ("hollow-box", 7305u, new Vector3(0.1f), new Vector3(128.5f, 160.5f, 40f), false, (byte)PhysShapeType.prim),
        ("hollow-cylinder", 7306u, new Vector3(1f), new Vector3(144.5f, 160.5f, 40f), false, (byte)PhysShapeType.prim),
        ("half-circle", 7307u, new Vector3(1f), new Vector3(160.5f, 160.5f, 40f), false, (byte)PhysShapeType.prim),
    };

    static PrimitiveBaseShape MesherShape(string kind)
    {
        PrimitiveBaseShape pbs = PrimitiveBaseShape.CreateBox();
        switch (kind)
        {
            case "hollow-box":
                pbs.ProfileHollow = 25000;
                break;
            case "hollow-cylinder":
                pbs.ProfileShape = ProfileShape.Circle;
                pbs.ProfileHollow = 25000;
                break;
            case "half-circle":
                pbs.ProfileShape = ProfileShape.HalfCircle;
                break;
            case "sculpt":
                pbs.SculptEntry = true;
                pbs.SculptTexture = new UUID("00000000-0000-0000-0000-000000007304");
                pbs.SculptType = (byte)SculptType.Sphere;
                break;
            default:
                throw new InvalidOperationException("mesher shape " + kind);
        }
        return pbs;
    }

    static string CameraShapesText()
    {
        string first = CaptureCameraShapes();
        string second = CaptureCameraShapes();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("camera shapes recording differed between two reads");
        return first;
    }

    static string CaptureCameraShapes()
    {
        var text = new StringBuilder("format 1\n");
        text.Append("scenario camera-shapes\n");
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("source JoltScene.cs 1150-1183 1217-1290 1546-1700 2681-2724\n");
        text.Append("prim JoltPrim.cs 241-262 577-578\n");
        text.Append("terrain 41C80000\n");
        var rays = new List<(string Name, Vector3 Origin, Vector3 Direction, float Length)>();
        foreach (var shape in MesherShapes)
        {
            PrimitiveBaseShape pbs = MesherShape(shape.Kind);
            text.Append($"shape {shape.Local} kind {shape.Kind} profile {pbs.ProfileCurve} path {pbs.PathCurve} hollow {pbs.ProfileHollow} sculpt {(pbs.SculptEntry ? 1 : 0)} physical {(shape.Physical ? 1 : 0)} buoyancy {(shape.Physical ? 1 : 0)} convex {(shape.ShapeType == (byte)PhysShapeType.convex ? 1 : 0)} size {F(shape.Size.X)} {F(shape.Size.Y)} {F(shape.Size.Z)} pos {F(shape.Position.X)} {F(shape.Position.Y)} {F(shape.Position.Z)}\n");
            Vector3 at = shape.Position;
            rays.Add(($"side-{shape.Local}", new Vector3(at.X - 4f, at.Y, at.Z), new Vector3(1f, 0f, 0f), 4f));
            rays.Add(($"middle-{shape.Local}", new Vector3(at.X, at.Y, 50f), new Vector3(0f, 0f, -1f), 30f));
            rays.Add(($"wall-{shape.Local}", new Vector3(at.X + 0.4f, at.Y, 50f), new Vector3(0f, 0f, -1f), 30f));
            if (shape.Kind == "half-circle")
            {
                rays.Add(($"cut-{shape.Local}", new Vector3(at.X + 0.1f, at.Y + 0.1f, 42f), new Vector3(0f, 0f, -1f), 30f));
                rays.Add(($"solid-{shape.Local}", new Vector3(at.X + 0.1f, at.Y - 0.4f, 42f), new Vector3(0f, 0f, -1f), 30f));
            }
        }
        var replies = new List<string>();
        var actors = new List<(uint Local, PhysicsActor Actor)>();
        var scenario = new Scenario
        {
            Name = "camera-shapes", DefaultDuration = _ => 3f / 11f,
            World = _ => (Enumerable.Repeat(25f, 256 * 256).ToArray(), 20f),
            Setup = run =>
            {
                if (run.Mesher == null)
                    throw new InvalidOperationException("the harness scene has no mesher");
                HoldCameraBudget(run.PhysicsScene);
                foreach (var shape in MesherShapes)
                {
                    PrimitiveBaseShape pbs = MesherShape(shape.Kind);
                    PhysicsActor actor = shape.ShapeType == (byte)PhysShapeType.prim
                        ? run.AddPart(pbs, shape.Size, shape.Position, Quaternion.Identity, shape.Physical, shape.Local)
                        : run.AsSimulatorAdds(run.PhysicsScene.AddPrimShape("harness part", pbs, shape.Position, shape.Size,
                            Quaternion.Identity, shape.Physical, false, shape.ShapeType, shape.Local));
                    if (shape.Physical)
                        actor.Buoyancy = 1f;
                    actors.Add((shape.Local, actor));
                    run.Actor = actor;
                }
                run.ActorSize = new Vector3(1f);
            },
            Input = run =>
            {
                if (run.Heartbeats == 2) RequireAnswered(replies, rays.Count);
                if (run.Heartbeats != 1) return;
                foreach (var ray in rays)
                {
                    string name = ray.Name;
                    run.PhysicsScene.RaycastWorld(ray.Origin, ray.Direction, ray.Length, (hit, pos, local, depth, normal) =>
                        replies.Add($"reply {name} hit {(hit ? 1 : 0)} pos {F(pos.X)} {F(pos.Y)} {F(pos.Z)} id {local} depth {F(depth)} normal {F(normal.X)} {F(normal.Y)} {F(normal.Z)}"));
                }
                if (replies.Count != 0)
                    throw new InvalidOperationException("a camera ray was answered before the next simulate");
            }
        };
        Harness.Run(scenario, new HarnessOptions { RateHz = 11, PhysicsRateHz = 0, Duration = 3f / 11f, WarmUpStep = false });
        if (replies.Count != rays.Count)
            throw new InvalidOperationException("camera replies " + replies.Count);
        foreach (var (local, actor) in actors)
            text.Append($"actor {local} pos {F(actor.Position.X)} {F(actor.Position.Y)} {F(actor.Position.Z)}\n");
        foreach (var ray in rays)
            text.Append($"ray {ray.Name} origin {F(ray.Origin.X)} {F(ray.Origin.Y)} {F(ray.Origin.Z)} dir {F(ray.Direction.X)} {F(ray.Direction.Y)} {F(ray.Direction.Z)} len {F(ray.Length)}\n");
        foreach (string reply in replies)
            text.Append(reply).Append('\n');
        return text.ToString().Replace("\r\n", "\n");
    }
    // Physical 1 m boxes over flat terrain at 25 m, dropped from Z 40 with
    // buoyancy 0. AddPrimShape makes each a dynamic body (JoltPrim.cs
    // 569-602) that the next Simulate wakes (JoltScene.cs 2752-2760). A part
    // added with linkTo calls link (JoltPrim.cs 1993-1996), and the next
    // Simulate welds the linkset into one compound body before it casts or
    // steps (RebuildCompoundNow 2070-2131, DrainDirtyLinksets 2768-2783).
    // After the given heartbeats the rays are queued, and the next Simulate
    // answers them before it steps (2803-2811). Two reads must match.
    sealed class FallPart
    {
        public uint Local;
        public Vector3 Position;
        public float Restitution = 0.5f;
        public uint LinkTo;
    }

    sealed class FallCase
    {
        public string Name;
        public string Prim;
        public FallPart[] Parts;
        public int Heartbeats;
        // The rays to queue, from the root parts' positions at queue time.
        public Func<Dictionary<uint, Vector3>, List<(string Name, Vector3 Origin, Vector3 Direction, float Length)>> Rays;
    }

    const int FallHeartbeats = 12;
    const int BounceHeartbeats = 26;

    static readonly FallCase CameraFall = new FallCase
    {
        Name = "camera-fall",
        Prim = "JoltPrim.cs 569-602 632-640",
        Parts = new[] { new FallPart { Local = 7401u, Position = new Vector3(128.5f, 64.5f, 40f) } },
        Heartbeats = FallHeartbeats,
        Rays = at => new()
        {
            ("restore", new Vector3(124.5f, 64.5f, 40f), new Vector3(1f, 0f, 0f), 8f),
            ("fallen", new Vector3(124.5f, 64.5f, at[7401u].Z), new Vector3(1f, 0f, 0f), 8f),
            ("top", new Vector3(128.5f, 64.5f, 45f), new Vector3(0f, 0f, -1f), 30f),
        },
    };

    // A one-metre child 3 m east of its root: the weld moves both as one body.
    static readonly FallCase CameraLinkset = new FallCase
    {
        Name = "camera-linkset",
        Prim = "JoltPrim.cs 569-640 1346-1352 1993-1996 2070-2131",
        Parts = new[]
        {
            new FallPart { Local = 7411u, Position = new Vector3(128.5f, 64.5f, 40f) },
            new FallPart { Local = 7412u, Position = new Vector3(131.5f, 64.5f, 40f), LinkTo = 7411u },
        },
        Heartbeats = FallHeartbeats,
        Rays = at => new()
        {
            ("restore", new Vector3(124.5f, 64.5f, 40f), new Vector3(1f, 0f, 0f), 8f),
            ("fallen", new Vector3(124.5f, 64.5f, at[7411u].Z), new Vector3(1f, 0f, 0f), 8f),
            ("child", new Vector3(135.5f, 64.5f, at[7411u].Z), new Vector3(-1f, 0f, 0f), 8f),
            ("top", new Vector3(128.5f, 64.5f, 45f), new Vector3(0f, 0f, -1f), 30f),
            ("child-top", new Vector3(131.5f, 64.5f, 45f), new Vector3(0f, 0f, -1f), 30f),
        },
    };

    // A child 3 m east of its root and 2 m lower lands first. Welded, it
    // carries the root down on its side and the body tips; two lone boxes
    // would land one after the other, level.
    static readonly FallCase CameraTip = new FallCase
    {
        Name = "camera-tip",
        Prim = "JoltPrim.cs 569-640 1346-1352 1993-1996 2070-2131",
        Parts = new[]
        {
            new FallPart { Local = 7431u, Position = new Vector3(128.5f, 96.5f, 40f) },
            new FallPart { Local = 7432u, Position = new Vector3(131.5f, 96.5f, 38f), LinkTo = 7431u },
        },
        Heartbeats = BounceHeartbeats,
        Rays = at => new()
        {
            ("top", new Vector3(128.5f, 96.5f, 45f), new Vector3(0f, 0f, -1f), 30f),
            ("child-top", new Vector3(131.5f, 96.5f, 45f), new Vector3(0f, 0f, -1f), 30f),
            ("between", new Vector3(130f, 96.5f, 45f), new Vector3(0f, 0f, -1f), 30f),
        },
    };

    // Two lone boxes, restitution 0.5 and 1.0 (the actor's Restitution, as
    // SceneObjectPart.AddToPhysics sets it, SceneObjectPart.cs 5072-5076),
    // after their first bounce off the terrain.
    static readonly FallCase CameraBounce = new FallCase
    {
        Name = "camera-bounce",
        Prim = "JoltPrim.cs 569-602 1392-1400",
        Parts = new[]
        {
            new FallPart { Local = 7421u, Position = new Vector3(120.5f, 64.5f, 40f), Restitution = 0.5f },
            new FallPart { Local = 7422u, Position = new Vector3(136.5f, 64.5f, 40f), Restitution = 1f },
        },
        Heartbeats = BounceHeartbeats,
        Rays = at => new()
        {
            ("wood", new Vector3(120.5f, 64.5f, 45f), new Vector3(0f, 0f, -1f), 30f),
            ("bouncy", new Vector3(136.5f, 64.5f, 45f), new Vector3(0f, 0f, -1f), 30f),
        },
    };

    // A root with a one-metre child 3 m east and one 3 m west, welded and
    // falling. At heartbeat 4 the east child is removed (RemovePrim, Destroy
    // and UnlinkChild, JoltScene.cs 1134-1142, JoltPrim.cs 1003-1005 and
    // 2044-2055) and rays are queued; the next Simulate rebuilds the root
    // without it before it answers them (2768-2783, 2796-2811). At
    // heartbeat 8 the west child goes too and the root is a lone body
    // again, carrying the velocity it had. At heartbeat 12 more rays are
    // queued. Two reads must match.
    const int UnlinkHeartbeats = 12;
    static readonly FallPart[] UnlinkParts =
    {
        new FallPart { Local = 7441u, Position = new Vector3(128.5f, 112.5f, 40f) },
        new FallPart { Local = 7442u, Position = new Vector3(131.5f, 112.5f, 40f), LinkTo = 7441u },
        new FallPart { Local = 7443u, Position = new Vector3(125.5f, 112.5f, 40f), LinkTo = 7441u },
    };
    static readonly (int Heartbeat, uint Local)[] UnlinkRemovals = { (4, 7442u), (8, 7443u) };

    static List<(string Name, Vector3 Origin, Vector3 Direction, float Length)> UnlinkRays(int heartbeat, float rootZ) =>
        heartbeat == 4
            ? new()
            {
                ("gone", new Vector3(131.5f, 112.5f, 45f), new Vector3(0f, 0f, -1f), 30f),
                ("gone-side", new Vector3(135.5f, 112.5f, rootZ), new Vector3(-1f, 0f, 0f), 6f),
                ("kept", new Vector3(125.5f, 112.5f, 45f), new Vector3(0f, 0f, -1f), 30f),
                ("root", new Vector3(128.5f, 112.5f, 45f), new Vector3(0f, 0f, -1f), 30f),
            }
            : new()
            {
                ("lone-gone", new Vector3(125.5f, 112.5f, 45f), new Vector3(0f, 0f, -1f), 30f),
                ("lone-west", new Vector3(124.5f, 112.5f, rootZ), new Vector3(1f, 0f, 0f), 8f),
                ("lone-top", new Vector3(128.5f, 112.5f, 45f), new Vector3(0f, 0f, -1f), 30f),
            };

    static string CameraUnlinkText()
    {
        string first = CaptureUnlink();
        string second = CaptureUnlink();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("camera-unlink recording differed between two reads");
        return first;
    }

    static string CaptureUnlink()
    {
        var text = new StringBuilder("format 1\n");
        text.Append("scenario camera-unlink\n");
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("source JoltScene.cs 1134-1142 2681-2724 2752-2783 2796-2811\n");
        text.Append("prim JoltPrim.cs 531-640 987-1011 1521-1546 2044-2131\n");
        text.Append("terrain 41C80000\n");
        var size = new Vector3(1f);
        foreach (FallPart part in UnlinkParts)
            text.Append($"shape {part.Local} size {F(size.X)} {F(size.Y)} {F(size.Z)} pos {F(part.Position.X)} {F(part.Position.Y)} {F(part.Position.Z)} density {F(1000f)} restitution {F(part.Restitution)} link {(part.LinkTo == 0 ? part.Local : part.LinkTo)}\n");
        text.Append($"heartbeats {UnlinkHeartbeats}\n");
        foreach (var (heartbeat, local) in UnlinkRemovals)
            text.Append($"remove {heartbeat} {local}\n");
        var rounds = new StringBuilder();
        int rays = 0;
        var replies = new List<string>();
        var actors = new Dictionary<uint, PhysicsActor>();
        var scenario = new Scenario
        {
            Name = "camera-unlink", DefaultDuration = _ => (UnlinkHeartbeats + 2) / 11f,
            World = _ => (Enumerable.Repeat(25f, 256 * 256).ToArray(), 20f),
            Setup = run =>
            {
                HoldCameraBudget(run.PhysicsScene);
                foreach (FallPart part in UnlinkParts)
                {
                    PhysicsActor linkTo = part.LinkTo == 0 ? null : actors[part.LinkTo];
                    PhysicsActor actor = run.AddPart(PrimitiveBaseShape.CreateBox(), size, part.Position, Quaternion.Identity, true, part.Local, linkTo);
                    actor.Restitution = part.Restitution;
                    actors[part.Local] = actor;
                }
                run.Actor = actors[UnlinkParts[0].Local];
                run.ActorSize = size;
            },
            Input = run =>
            {
                if (actors.Count == 0) return;
                if (run.Heartbeats == 5 || run.Heartbeats == UnlinkHeartbeats + 1) RequireAnswered(replies, rays);
                foreach (var (heartbeat, local) in UnlinkRemovals)
                    if (run.Heartbeats == heartbeat)
                        run.PhysicsScene.RemovePrim(actors[local]);
                if (run.Heartbeats != 4 && run.Heartbeats != UnlinkHeartbeats) return;
                if (replies.Count != rays)
                    throw new InvalidOperationException("camera rays left unanswered");
                Vector3 at = actors[UnlinkParts[0].Local].Position;
                rounds.Append($"round {run.Heartbeats}\n");
                rounds.Append($"queued {UnlinkParts[0].Local} pos {F(at.X)} {F(at.Y)} {F(at.Z)}\n");
                foreach (var ray in UnlinkRays(run.Heartbeats, at.Z))
                {
                    string name = ray.Name;
                    rounds.Append($"ray {name} origin {F(ray.Origin.X)} {F(ray.Origin.Y)} {F(ray.Origin.Z)} dir {F(ray.Direction.X)} {F(ray.Direction.Y)} {F(ray.Direction.Z)} len {F(ray.Length)}\n");
                    rays++;
                    run.PhysicsScene.RaycastWorld(ray.Origin, ray.Direction, ray.Length, (hit, pos, id, depth, normal) =>
                        replies.Add($"reply {name} hit {(hit ? 1 : 0)} pos {F(pos.X)} {F(pos.Y)} {F(pos.Z)} id {id} depth {F(depth)} normal {F(normal.X)} {F(normal.Y)} {F(normal.Z)}"));
                }
                if (replies.Count != rays - UnlinkRays(run.Heartbeats, at.Z).Count)
                    throw new InvalidOperationException("a camera ray was answered before the next simulate");
            }
        };
        Harness.Run(scenario, new HarnessOptions { RateHz = 11, PhysicsRateHz = 0, Duration = (UnlinkHeartbeats + 2) / 11f, WarmUpStep = false });
        if (rays == 0 || replies.Count != rays)
            throw new InvalidOperationException("camera replies " + replies.Count);
        text.Append(rounds);
        foreach (string reply in replies)
            text.Append(reply).Append('\n');
        return text.ToString().Replace("\r\n", "\n");
    }

    static string CameraFallText() => FallText(CameraFall);
    static string CameraLinksetText() => FallText(CameraLinkset);
    static string CameraBounceText() => FallText(CameraBounce);
    static string CameraTipText() => FallText(CameraTip);

    static string FallText(FallCase c)
    {
        string first = CaptureFall(c);
        string second = CaptureFall(c);
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException(c.Name + " recording differed between two reads");
        return first;
    }

    static string CaptureFall(FallCase c)
    {
        var text = new StringBuilder("format 1\n");
        text.Append("scenario ").Append(c.Name).Append('\n');
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("source JoltScene.cs 2681-2724 2752-2783 2796-2811\n");
        text.Append("prim ").Append(c.Prim).Append('\n');
        text.Append("terrain 41C80000\n");
        var size = new Vector3(1f);
        foreach (FallPart part in c.Parts)
            text.Append($"shape {part.Local} size {F(size.X)} {F(size.Y)} {F(size.Z)} pos {F(part.Position.X)} {F(part.Position.Y)} {F(part.Position.Z)} density {F(1000f)} restitution {F(part.Restitution)} link {(part.LinkTo == 0 ? part.Local : part.LinkTo)}\n");
        text.Append($"heartbeats {c.Heartbeats}\n");
        var rays = new List<(string Name, Vector3 Origin, Vector3 Direction, float Length)>();
        var replies = new List<string>();
        var actors = new Dictionary<uint, PhysicsActor>();
        var queuedAt = new Dictionary<uint, Vector3>();
        var scenario = new Scenario
        {
            Name = c.Name, DefaultDuration = _ => (c.Heartbeats + 2) / 11f,
            World = _ => (Enumerable.Repeat(25f, 256 * 256).ToArray(), 20f),
            Setup = run =>
            {
                HoldCameraBudget(run.PhysicsScene);
                foreach (FallPart part in c.Parts)
                {
                    PhysicsActor linkTo = part.LinkTo == 0 ? null : actors[part.LinkTo];
                    PhysicsActor actor = run.AddPart(PrimitiveBaseShape.CreateBox(), size, part.Position, Quaternion.Identity, true, part.Local, linkTo);
                    actor.Restitution = part.Restitution;
                    actors[part.Local] = actor;
                }
                run.Actor = actors[c.Parts[0].Local];
                run.ActorSize = size;
            },
            Input = run =>
            {
                if (run.Heartbeats == c.Heartbeats + 1) RequireAnswered(replies, rays.Count);
                if (run.Heartbeats != c.Heartbeats || actors.Count == 0) return;
                foreach (FallPart part in c.Parts)
                    if (part.LinkTo == 0)
                        queuedAt[part.Local] = actors[part.Local].Position;
                rays.AddRange(c.Rays(queuedAt));
                foreach (var ray in rays)
                {
                    string name = ray.Name;
                    run.PhysicsScene.RaycastWorld(ray.Origin, ray.Direction, ray.Length, (hit, pos, id, depth, normal) =>
                        replies.Add($"reply {name} hit {(hit ? 1 : 0)} pos {F(pos.X)} {F(pos.Y)} {F(pos.Z)} id {id} depth {F(depth)} normal {F(normal.X)} {F(normal.Y)} {F(normal.Z)}"));
                }
                if (replies.Count != 0)
                    throw new InvalidOperationException("a camera ray was answered before the next simulate");
            }
        };
        Harness.Run(scenario, new HarnessOptions { RateHz = 11, PhysicsRateHz = 0, Duration = (c.Heartbeats + 2) / 11f, WarmUpStep = false });
        if (rays.Count == 0 || replies.Count != rays.Count)
            throw new InvalidOperationException("camera replies " + replies.Count);
        foreach (var (local, at) in queuedAt)
            text.Append($"queued {local} pos {F(at.X)} {F(at.Y)} {F(at.Z)}\n");
        foreach (var ray in rays)
            text.Append($"ray {ray.Name} origin {F(ray.Origin.X)} {F(ray.Origin.Y)} {F(ray.Origin.Z)} dir {F(ray.Direction.X)} {F(ray.Direction.Y)} {F(ray.Direction.Z)} len {F(ray.Length)}\n");
        foreach (string reply in replies)
            text.Append(reply).Append('\n');
        return text.ToString().Replace("\r\n", "\n");
    }
}
