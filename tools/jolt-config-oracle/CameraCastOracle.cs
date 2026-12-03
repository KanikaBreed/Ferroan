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
}
