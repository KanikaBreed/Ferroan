// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// Calls pinned RaycastWorld (JoltScene.cs 2681-2690), DrainCameraRays
// (2693-2705), AnswerCameraRay (2707-2724) and Dispose (3721-3724). The base
// miss is PhysicsScene.cs 327-329. The filter is AllPrims. The viewer
// constraint case records SendCameraConstraint from the real presence callback.

using System.Globalization;
using System.Reflection;
using System.Text;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Region.Framework.Scenes;
using System.Runtime.CompilerServices;
using OpenSim.Region.PhysicsModules.Jolt;
using OpenSim.Region.PhysicsModules.Jolt.Backend;
using OpenSim.Region.PhysicsModules.SharedBase;

namespace Ferroan.JoltConfigOracle;

static class CameraOracle
{
    internal static string Capture()
    {
        string first = Read();
        string second = Read();
        if (first != second)
            throw new InvalidOperationException("camera capture differed between two reads");
        return first;
    }

    static string Read()
    {
        var text = new StringBuilder();
        text.Append("format 1\n");
        text.Append("method RaycastWorld\n");
        text.Append("source 2676-2741\n");
        text.Append("drain 2693-2705\n");
        text.Append("answer 2707-2724\n");
        text.Append("teardown 3721-3724\n");
        text.Append("base PhysicsScene.cs 327-329\n");
        text.Append("filter AllPrims\n");
        text.Append("filter_bits 22\n");
        text.Append("layers Static Dynamic Sensor\n");
        text.Append("phantom included\n");
        text.Append("terrain excluded\n");
        text.Append("avatar excluded\n");
        text.Append("native not_called\n");
        Constraint(text);
        Sort(text);

        Closest(text);
        None(text);
        Budget(text);
        Disabled(text);
        Teardown(text);
        NullCallback(text);
        return text.ToString();
    }

    static void Constraint(StringBuilder text)
    {
        var scene = PhysicsEnabledOracle.OpenScene("CameraPlane", true);
        var part = new SceneObjectPart(UUID.Zero, PrimitiveBaseShape.CreateBox(), new Vector3(4f), Quaternion.Identity, Vector3.Zero);
        _ = new SceneObjectGroup(part);
        var parts = (Dictionary<uint, SceneObjectPart>)typeof(SceneGraph)
            .GetField("m_scenePartsByLocalID", BindingFlags.Instance | BindingFlags.NonPublic).GetValue(scene.SceneGraph);
        parts.Add(42, part);
        var presence = (ScenePresence)RuntimeHelpers.GetUninitializedObject(typeof(ScenePresence));
        GC.SuppressFinalize(presence);
        typeof(EntityBase).GetField("m_scene", BindingFlags.Instance | BindingFlags.NonPublic).SetValue(presence, scene);
        var client = DispatchProxy.Create<IClientAPI, CameraPlaneClient>();
        presence.ControllingClient = client;
        var planes = ((CameraPlaneClient)client).Planes;
        var point = new Vector3(12.35f, 10.16f, 9.75f);
        var normal = new Vector3(0.504f, 0.865f, 0.004f);
        presence.RayCastCameraCallback(true, point, 42, 3f, normal);
        presence.RayCastCameraCallback(true, point, 42, 3f, normal);
        presence.RayCastCameraCallback(false, Vector3.Zero, 0, 0f, Vector3.Zero);
        presence.RayCastCameraCallback(false, Vector3.Zero, 0, 0f, Vector3.Zero);
        if (planes.Count != 2)
            throw new InvalidOperationException("expected a hit plane and one reset");
        text.Append("constraint_hit");
        Append(text, point);
        Append(text, normal);
        text.Append('\n');
        foreach (var plane in planes)
        {
            var packet = new OpenMetaverse.Packets.CameraConstraintPacket();
            packet.CameraCollidePlane.Plane = plane;
            text.Append($"constraint_body {Convert.ToHexString(packet.ToBytes().AsSpan(7))}\n");
            text.Append($"constraint_plane {Bits(plane.X)} {Bits(plane.Y)} {Bits(plane.Z)} {Bits(plane.W)}\n");
        }
    }

    // Private SortByFraction (JoltPhysicsBackend.RayCasts.cs 365-366) on 32
    // kept hits with tied fractions, through the pinned .NET Span.Sort. Body i
    // starts at index i. The fractions repeat 0.25, 0.75, 0.5 from index 1,
    // and index 0 is 0.75, so the first of the tied closest hits is the
    // sort's choice, not the start order's.
    static void Sort(StringBuilder text)
    {
        Type backend = typeof(JoltPhysicsBackend);
        Type result = backend.GetNestedType("NativeRayCastResult", BindingFlags.NonPublic)
            ?? throw new InvalidOperationException("NativeRayCastResult was not found");
        MethodInfo sort = backend.GetMethod("SortByFraction", BindingFlags.NonPublic | BindingFlags.Static)
            ?? throw new InvalidOperationException("SortByFraction was not found");
        Type span = typeof(Span<>).MakeGenericType(result);
        var call = new System.Reflection.Emit.DynamicMethod("SortKept", null, new[] { typeof(Array) }, backend.Module, true);
        var il = call.GetILGenerator();
        il.Emit(System.Reflection.Emit.OpCodes.Ldarg_0);
        il.Emit(System.Reflection.Emit.OpCodes.Castclass, result.MakeArrayType());
        il.Emit(System.Reflection.Emit.OpCodes.Newobj, span.GetConstructor(new[] { result.MakeArrayType() }));
        il.Emit(System.Reflection.Emit.OpCodes.Call, sort);
        il.Emit(System.Reflection.Emit.OpCodes.Ret);
        var run = (Action<Array>)call.CreateDelegate(typeof(Action<Array>));
        FieldInfo body = result.GetField("BodyId");
        FieldInfo fraction = result.GetField("Fraction");
        float[] cycle = { 0.25f, 0.75f, 0.5f };
        Array kept = Array.CreateInstance(result, 32);
        text.Append("\ncase sort\nsource JoltPhysicsBackend.RayCasts.cs 323-325 365-366\nsort_in");
        for (int i = 0; i < 32; i++)
        {
            object hit = Activator.CreateInstance(result);
            float f = i == 0 ? 0.75f : cycle[(i - 1) % 3];
            body.SetValue(hit, (uint)i);
            fraction.SetValue(hit, f);
            kept.SetValue(hit, i);
            text.Append(' ').Append(Bits(f));
        }
        text.Append('\n');
        run(kept);
        text.Append("sort_out");
        for (int i = 0; i < 32; i++)
            text.Append(' ').Append(((uint)body.GetValue(kept.GetValue(i))).ToString(CultureInfo.InvariantCulture));
        text.Append('\n');
    }

    static void Closest(StringBuilder text)
    {
        text.Append("\ncase closest\n");
        var scene = Scene(30f);
        var backend = Backend(scene, false);
        var replies = new List<string>();
        Enqueue(scene, backend, text, replies, 4f, 1f, 2.5f);
        scene.Simulate(0.0909f);
        Finish(text, backend, replies, scene, 1, 0);
        string depth = Field(replies[0], 6);
        if (depth != Bits(1f))
            throw new InvalidOperationException("closest depth " + depth);
    }

    static void None(StringBuilder text)
    {
        text.Append("\ncase none\n");
        var scene = Scene(30f);
        var backend = Backend(scene, false);
        var replies = new List<string>();
        Enqueue(scene, backend, text, replies);
        scene.Simulate(0.0909f);
        Finish(text, backend, replies, scene, 1, 0);
        if (!replies[0].StartsWith("reply 0 ", StringComparison.Ordinal))
            throw new InvalidOperationException("none hit " + replies[0]);
    }

    static void Budget(StringBuilder text)
    {
        text.Append("\ncase budget\nphase 1\n");
        var scene = Scene(1f);
        var backend = Backend(scene, true);
        var replies = new List<string>();
        Enqueue(scene, backend, text, replies, 1f);
        Enqueue(scene, backend, text, replies);
        Enqueue(scene, backend, text, replies);
        scene.Simulate(0.0909f);
        int queued = Queued(scene);
        Finish(text, backend, replies, scene, 1, 2);
        if (queued != 2)
            throw new InvalidOperationException("budget queued " + queued.ToString(CultureInfo.InvariantCulture));
        text.Append("phase 2\n");
        backend.CameraFilters.Clear();
        int from = replies.Count;
        scene.Simulate(0.0909f);
        var second = new List<string>();
        for (int i = from; i < replies.Count; i++)
            second.Add(replies[i]);
        Finish(text, backend, second, scene, 2, 0);
    }

    static void Disabled(StringBuilder text)
    {
        text.Append("\ncase disabled\nbudget 0\n");
        var scene = Scene(0f);
        var replies = new List<string>();
        scene.RaycastWorld(Origin(), Direction(), 10f, Callback(replies));
        if (replies.Count != 1)
            throw new InvalidOperationException("disabled replies " + replies.Count.ToString(CultureInfo.InvariantCulture));
        text.Append(replies[0]).Append('\n');
        text.Append("queued 0\n");
        if (Field(replies[0], 6) != Bits(999999999999f))
            throw new InvalidOperationException("disabled depth " + replies[0]);
    }

    static void Teardown(StringBuilder text)
    {
        text.Append("\ncase teardown\n");
        var scene = Scene(30f);
        var backend = Backend(scene, false);
        var replies = new List<string>();
        Enqueue(scene, backend, text, replies);
        Enqueue(scene, backend, text, replies);
        scene.Dispose();
        if (replies.Count != 2)
            throw new InvalidOperationException("teardown replies " + replies.Count.ToString(CultureInfo.InvariantCulture));
        foreach (string reply in replies)
        {
            text.Append(reply).Append('\n');
            if (!reply.StartsWith("reply 0 ", StringComparison.Ordinal) || Field(reply, 6) != Bits(0f))
                throw new InvalidOperationException("teardown reply " + reply);
        }
    }

    static void NullCallback(StringBuilder text)
    {
        text.Append("\ncase null-callback\n");
        var scene = Scene(30f);
        scene.RaycastWorld(Origin(), Direction(), 10f, null);
        text.Append("callbacks 0\n");
        if (Queued(scene) != 0)
            throw new InvalidOperationException("null callback queued a ray");
    }

    static void Enqueue(JoltScene scene, RecordingBackend backend, StringBuilder text, List<string> replies, params float[] distances)
    {
        var hits = new RayHit[distances.Length];
        text.Append("cast\n");
        for (int i = 0; i < distances.Length; i++)
        {
            hits[i] = Hit(distances[i], 42);
            text.Append("hit ").Append(Bits(distances[i])).Append(" 42");
            Append(text, hits[i].Point);
            Append(text, hits[i].Normal);
            text.Append('\n');
        }
        text.Append("end\n");
        backend.CameraScripts.Add(hits);
        scene.RaycastWorld(Origin(), Direction(), 10f, Callback(replies));
    }

    static void Finish(StringBuilder text, RecordingBackend backend, List<string> replies, JoltScene scene, int expectReplies, int expectQueued)
    {
        if (backend.CameraFilters.Count == 0 || backend.CameraFilters.Exists(filter => filter != 22u))
            throw new InvalidOperationException("camera filter " + string.Join(",", backend.CameraFilters));
        text.Append("filter 22\n");
        if (replies.Count != expectReplies)
            throw new InvalidOperationException("replies " + replies.Count.ToString(CultureInfo.InvariantCulture));
        foreach (string reply in replies)
            text.Append(reply).Append('\n');
        int queued = Queued(scene);
        text.Append("queued ").Append(queued.ToString(CultureInfo.InvariantCulture)).Append('\n');
        if (queued != expectQueued)
            throw new InvalidOperationException("queued " + queued.ToString(CultureInfo.InvariantCulture));
    }

    static RaycastCallback Callback(List<string> replies)
    {
        return (hit, pos, id, distance, normal) =>
        {
            var line = new StringBuilder();
            line.Append("reply ").Append(hit ? "1" : "0");
            Append(line, pos);
            line.Append(' ').Append(id.ToString(CultureInfo.InvariantCulture));
            line.Append(' ').Append(Bits(distance));
            Append(line, normal);
            replies.Add(line.ToString());
        };
    }

    static JoltScene Scene(float budgetMs)
    {
        var scene = new JoltScene();
        typeof(JoltScene).GetProperty("RegionName").SetValue(scene, "fixture");
        Set(scene, "_regionSizeX", 256);
        Set(scene, "_regionSizeY", 256);
        object config = typeof(JoltScene).GetField("_joltConfig", BindingFlags.Instance | BindingFlags.NonPublic).GetValue(scene)
            ?? throw new InvalidOperationException("JoltScene has no config");
        config.GetType().GetField("CameraRayBudgetMs").SetValue(config, budgetMs);
        return scene;
    }

    static RecordingBackend Backend(JoltScene scene, bool spin)
    {
        var backend = new RecordingBackend { RecordHeartbeat = true, RecordCamera = true, SpinFirst = spin };
        Set(scene, "_backend", backend);
        return backend;
    }

    static Vector3 Origin() => new Vector3(128f, 128f, 30f);
    static Vector3 Direction() => new Vector3(0f, 0f, -1f);

    static RayHit Hit(float distance, uint id)
    {
        return new RayHit
        {
            Distance = distance,
            UserData = id,
            ChildUserData = 0,
            Point = new System.Numerics.Vector3(128f, 128f, 30f - distance),
            Normal = new System.Numerics.Vector3(0f, 0f, 1f),
        };
    }

    static int Queued(JoltScene scene)
    {
        object queue = typeof(JoltScene).GetField("_cameraRays", BindingFlags.Instance | BindingFlags.NonPublic).GetValue(scene)
            ?? throw new InvalidOperationException("camera queue is missing");
        return (int)queue.GetType().GetProperty("Count").GetValue(queue);
    }

    static void Set(object target, string name, object value)
    {
        FieldInfo field = target.GetType().GetField(name, BindingFlags.Instance | BindingFlags.NonPublic)
            ?? throw new InvalidOperationException(name + " is missing");
        field.SetValue(target, value);
    }

    static string Field(string line, int index)
    {
        string[] parts = line.Split(' ');
        return parts[index];
    }

    static void Append(StringBuilder text, System.Numerics.Vector3 value)
    {
        text.Append(' ').Append(Bits(value.X));
        text.Append(' ').Append(Bits(value.Y));
        text.Append(' ').Append(Bits(value.Z));
    }

    static void Append(StringBuilder text, Vector3 value)
    {
        text.Append(' ').Append(Bits(value.X));
        text.Append(' ').Append(Bits(value.Y));
        text.Append(' ').Append(Bits(value.Z));
    }

    static string Bits(float value)
        => BitConverter.SingleToInt32Bits(value).ToString("X8", CultureInfo.InvariantCulture);
}


public class CameraPlaneClient : DispatchProxy
{
    public List<Vector4> Planes { get; } = new();
    protected override object Invoke(MethodInfo method, object[] args)
    {
        if (method.Name != nameof(IClientAPI.SendCameraConstraint))
            throw new InvalidOperationException("unexpected client call " + method.Name);
        Planes.Add((Vector4)args[0]);
        return null;
    }
}
