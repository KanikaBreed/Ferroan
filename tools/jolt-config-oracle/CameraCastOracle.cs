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
                foreach (var shape in CameraShapes)
                {
                    PrimitiveBaseShape prim = shape.Kind == "box" ? PrimitiveBaseShape.CreateBox() : PrimitiveBaseShape.CreateSphere();
                    run.Actor = run.AddPart(prim, shape.Size, shape.Position, Quaternion.Identity, false, shape.Local);
                }
                run.ActorSize = new Vector3(1f);
            },
            Input = run =>
            {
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
    // A lone physical 1 m box over flat terrain at 25 m, dropped from Z 40
    // with buoyancy 0: AddPrimShape makes it a dynamic body
    // (JoltPrim.cs 581-602) that the next Simulate wakes (2752-2760) and
    // every step moves. After FallHeartbeats heartbeats two horizontal rays
    // are queued, one at the restore height and one at the box's current
    // height, and the next Simulate answers them before it steps
    // (2803-2811). Two reads must match.
    const int FallHeartbeats = 12;

    static string CameraFallText()
    {
        string first = CaptureCameraFall();
        string second = CaptureCameraFall();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("camera fall recording differed between two reads");
        return first;
    }

    static string CaptureCameraFall()
    {
        var text = new StringBuilder("format 1\n");
        text.Append("scenario camera-fall\n");
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("source JoltScene.cs 2681-2724 2752-2760 2803-2811\n");
        text.Append("prim JoltPrim.cs 569-602 632-640\n");
        text.Append("terrain 41C80000\n");
        const uint local = 7401u;
        var size = new Vector3(1f);
        var start = new Vector3(128.5f, 64.5f, 40f);
        text.Append($"shape {local} size {F(size.X)} {F(size.Y)} {F(size.Z)} pos {F(start.X)} {F(start.Y)} {F(start.Z)} density {F(1000f)}\n");
        text.Append($"heartbeats {FallHeartbeats}\n");
        var rays = new List<(string Name, Vector3 Origin, Vector3 Direction, float Length)>();
        var replies = new List<string>();
        PhysicsActor box = null;
        Vector3 queuedAt = Vector3.Zero;
        var scenario = new Scenario
        {
            Name = "camera-fall", DefaultDuration = _ => (FallHeartbeats + 2) / 11f,
            World = _ => (Enumerable.Repeat(25f, 256 * 256).ToArray(), 20f),
            Setup = run =>
            {
                box = run.AddPart(PrimitiveBaseShape.CreateBox(), size, start, Quaternion.Identity, true, local);
                run.Actor = box;
                run.ActorSize = size;
            },
            Input = run =>
            {
                if (run.Heartbeats != FallHeartbeats || box == null) return;
                queuedAt = box.Position;
                rays.Add(("restore", new Vector3(start.X - 4f, start.Y, start.Z), new Vector3(1f, 0f, 0f), 8f));
                rays.Add(("fallen", new Vector3(start.X - 4f, start.Y, queuedAt.Z), new Vector3(1f, 0f, 0f), 8f));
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
        Harness.Run(scenario, new HarnessOptions { RateHz = 11, PhysicsRateHz = 0, Duration = (FallHeartbeats + 2) / 11f, WarmUpStep = false });
        if (replies.Count != rays.Count || rays.Count != 2)
            throw new InvalidOperationException("camera replies " + replies.Count);
        text.Append($"queued pos {F(queuedAt.X)} {F(queuedAt.Y)} {F(queuedAt.Z)}\n");
        foreach (var ray in rays)
            text.Append($"ray {ray.Name} origin {F(ray.Origin.X)} {F(ray.Origin.Y)} {F(ray.Origin.Z)} dir {F(ray.Direction.X)} {F(ray.Direction.Y)} {F(ray.Direction.Z)} len {F(ray.Length)}\n");
        foreach (string reply in replies)
            text.Append(reply).Append('\n');
        return text.ToString().Replace("\r\n", "\n");
    }
}
