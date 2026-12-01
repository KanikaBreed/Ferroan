// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// Calls pinned RaycastWorld (JoltScene.cs 2681-2690), DrainCameraRays
// (2693-2705), AnswerCameraRay (2707-2724) and Dispose (3721-3724). The base
// miss is PhysicsScene.cs 327-329. The filter is AllPrims. The viewer
// constraint plane is not called. Foundation.Init is not called.

using System.Globalization;
using System.Reflection;
using System.Text;
using OpenMetaverse;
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
        text.Append("constraint_plane pending ScenePresence.cs 2683-2692 and 2716-2737\n");

        Closest(text);
        None(text);
        Budget(text);
        Disabled(text);
        Teardown(text);
        NullCallback(text);
        return text.ToString();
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
