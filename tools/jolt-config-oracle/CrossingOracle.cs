// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// Calls JoltPrim.CrossingFailure (944-955) and LeaveOutOfBounds (902-908) on an
// uninitialised prim. The parked body is a recording id, so Unpark restores it
// and does not cook. A parked id of 0 still clamps the pose. CreateBody counts
// one rebuild request and returns an invalid id, so the replacement is not
// cooked. LeaveOutOfBounds with a valid body removes that body.
// Foundation.Init is not called.
using System.Globalization;
using System.Reflection;
using System.Runtime.CompilerServices;
using System.Security.Cryptography;
using System.Text;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Region.PhysicsModules.Jolt;
using OpenSim.Region.PhysicsModules.Jolt.Backend;

namespace Ferroan.JoltConfigOracle;

static class CrossingOracle
{
    internal static string Capture()
    {
        if (!BitConverter.IsLittleEndian)
            throw new InvalidOperationException("the crossing digest is little-endian");
        string first = Build();
        string second = Build();
        if (first != second)
            throw new InvalidOperationException("crossing capture differed between two reads");
        return first;
    }

    static string Build()
    {
        Type primType = typeof(JoltScene).Assembly.GetType("OpenSim.Region.PhysicsModules.Jolt.JoltPrim")
            ?? throw new InvalidOperationException("JoltPrim was not in the Jolt assembly");
        float minSim = Constants.MinSimulationHeight;
        float maxSim = Constants.MaxSimulationHeight;
        float minBody = (float)Field(primType, "MinBodyZ").GetValue(null);
        float maxBody = (float)Field(primType, "MaxBodyZ").GetValue(null);
        var identity = new Quaternion(0f, 0f, 0f, 1f);
        var turned = new Quaternion(0.25f, -0.5f, 0.125f, 1f);
        var moving = new Vector3(1f, 2f, 3f);
        var spinning = new Vector3(4f, 5f, 6f);
        var boundsLinear = new Vector3(7f, 8f, 9f);
        var boundsAngular = new Vector3(10f, 11f, 12f);

        var cases = new StringBuilder();
        using var sha = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);

        void Keep(string name, string kind, int regionX, int regionY, Pose before, Pose after, bool hash)
        {
            cases.Append("case ").Append(name).Append('\n');
            cases.Append("kind ").Append(kind).Append('\n');
            cases.Append("region ").Append(regionX.ToString(CultureInfo.InvariantCulture)).Append(' ');
            cases.Append(regionY.ToString(CultureInfo.InvariantCulture)).Append('\n');
            cases.Append("threw ").Append(after.Threw).Append('\n');
            cases.Append(PoseText("before", before));
            cases.Append(PoseText("after", after));
            cases.Append("removed ").Append(after.Removed ? "true" : "false").Append('\n');
            cases.Append("rebuilds ").Append(after.Rebuilds.ToString(CultureInfo.InvariantCulture)).Append('\n');
            if (!hash)
                return;
            foreach (float word in after.Words())
                sha.AppendData(BitConverter.GetBytes(word));
        }

        var outside = Failure(primType, 256, 256, "Crossing", new Vector3(-4f, 300f, 10f), moving, spinning, identity, 0u, 1u);
        Expect("failure-outside", outside.after, "none", "None", 1u, 0u, false, 0);
        Keep("failure-outside", "failure", 256, 256, outside.before, outside.after, true);

        var low = Failure(primType, 256, 256, "Crossing", new Vector3(10f, 20f, -1000f), moving, spinning, identity, 0u, 1u);
        Expect("failure-z-low", low.after, "none", "None", 1u, 0u, false, 0);
        Keep("failure-z-low", "failure", 256, 256, low.before, low.after, true);

        var high = Failure(primType, 256, 256, "Crossing", new Vector3(10f, 20f, 100000f), moving, spinning, identity, 0u, 1u);
        Expect("failure-z-high", high.after, "none", "None", 1u, 0u, false, 0);
        Keep("failure-z-high", "failure", 256, 256, high.before, high.after, true);

        var ignored = Failure(primType, 256, 256, "None", new Vector3(-4f, 300f, 10f), moving, spinning, identity, 0u, 1u);
        Expect("failure-ignored", ignored.after, "none", "None", 0u, 1u, false, 0);
        Keep("failure-ignored", "failure", 256, 256, ignored.before, ignored.after, true);

        var edge = Failure(primType, 512, 512, "Crossing", new Vector3(-1f, 600f, 10f), moving, spinning, identity, 0u, 1u);
        Expect("failure-edge-512", edge.after, "none", "None", 1u, 0u, false, 0);
        Keep("failure-edge-512", "failure", 512, 512, edge.before, edge.after, true);

        var empty = Failure(primType, 0, 256, "Crossing", new Vector3(-4f, 10f, 10f), moving, spinning, identity, 0u, 1u);
        Expect("failure-empty-region", empty.after, "ArgumentException", "Crossing", 0u, 1u, false, 0);
        Keep("failure-empty-region", "failure-throw", 0, 256, empty.before, empty.after, false);

        var missing = Failure(primType, 256, 256, "Crossing", new Vector3(-4f, 300f, 10f), moving, spinning, identity, 0u, 0u);
        Expect("failure-no-parked", missing.after, "none", "None", 0u, 0u, false, 1);
        Keep("failure-no-parked", "failure", 256, 256, missing.before, missing.after, true);

        var boundsLow = Bounds(primType, new Vector3(-4f, 300f, -500f), turned, boundsLinear, boundsAngular, 0u);
        Expect("bounds-low-z", boundsLow.after, "none", "OutOfBounds", 0u, 0u, false, 0);
        Keep("bounds-low-z", "bounds", 256, 256, boundsLow.before, boundsLow.after, true);

        var boundsHigh = Bounds(primType, new Vector3(1f, 2f, 200000f), turned, boundsLinear, boundsAngular, 0u);
        Expect("bounds-high-z", boundsHigh.after, "none", "OutOfBounds", 0u, 0u, false, 0);
        Keep("bounds-high-z", "bounds", 256, 256, boundsHigh.before, boundsHigh.after, true);

        var boundsIn = Bounds(primType, new Vector3(1f, 2f, 30f), turned, boundsLinear, boundsAngular, 0u);
        Expect("bounds-inside-z", boundsIn.after, "none", "OutOfBounds", 0u, 0u, false, 0);
        Keep("bounds-inside-z", "bounds", 256, 256, boundsIn.before, boundsIn.after, true);

        var boundsBody = Bounds(primType, new Vector3(1f, 2f, 30f), turned, boundsLinear, boundsAngular, 1u);
        Expect("bounds-remove-body", boundsBody.after, "none", "OutOfBounds", 0u, 0u, true, 0);
        Keep("bounds-remove-body", "bounds", 256, 256, boundsBody.before, boundsBody.after, true);

        var text = new StringBuilder();
        text.Append("format 1\n");
        text.Append("method CrossingFailure\n");
        text.Append("method LeaveOutOfBounds\n");
        text.Append("source JoltPrim.cs 902-908\n");
        text.Append("source JoltPrim.cs 944-955\n");
        text.Append("native not_called\n");
        text.Append("min_simulation_height ").Append(Bits(minSim)).Append('\n');
        text.Append("max_simulation_height ").Append(Bits(maxSim)).Append('\n');
        text.Append("min_body_z ").Append(Bits(minBody)).Append('\n');
        text.Append("max_body_z ").Append(Bits(maxBody)).Append('\n');
        text.Append("lift ").Append(Bits(0.2f)).Append('\n');
        text.Append("edge ").Append(Bits(0.5f)).Append('\n');
        text.Append("byte_order little-endian\n");
        text.Append("digest ").Append(Hex(sha.GetHashAndReset())).Append('\n');
        text.Append(cases);
        return text.ToString();
    }

    static (Pose before, Pose after) Failure(Type primType, int regionX, int regionY, string away, Vector3 position, Vector3 linear, Vector3 angular, Quaternion orientation, uint body, uint parked)
    {
        var scene = new JoltScene();
        var backend = new RecordingBackend { RecordCrossing = true };
        SetRegion(scene, regionX, regionY);
        object prim = Prim(primType, scene, backend, away, position, linear, angular, orientation, body, parked);
        Pose before = Read(prim, backend, "none");
        string threw = "none";
        try
        {
            Invoke(prim, "CrossingFailure", null);
        }
        catch (ArgumentException)
        {
            threw = "ArgumentException";
        }
        return (before, Read(prim, backend, threw));
    }

    static (Pose before, Pose after) Bounds(Type primType, Vector3 position, Quaternion orientation, Vector3 linear, Vector3 angular, uint body)
    {
        var scene = new JoltScene();
        var backend = new RecordingBackend { RecordCrossing = true };
        SetRegion(scene, 256, 256);
        object prim = Prim(primType, scene, backend, "None", position, linear, angular, new Quaternion(0f, 0f, 0f, 0f), body, 0u);
        Pose before = Read(prim, backend, "none");
        Invoke(prim, "LeaveOutOfBounds", new object[] { position, orientation });
        return (before, Read(prim, backend, "none"));
    }

    static void Expect(string name, Pose after, string threw, string away, uint body, uint parked, bool removed, int rebuilds)
    {
        if (after.Threw == threw && after.Away == away && after.Body == body && after.Parked == parked && after.Removed == removed && after.Rebuilds == rebuilds)
            return;
        throw new InvalidOperationException(
            name + " threw " + after.Threw + " away " + after.Away + " body " + after.Body.ToString(CultureInfo.InvariantCulture)
            + " parked " + after.Parked.ToString(CultureInfo.InvariantCulture) + " removed " + after.Removed.ToString()
            + " rebuilds " + after.Rebuilds.ToString(CultureInfo.InvariantCulture));
    }

    static object Prim(Type primType, JoltScene scene, RecordingBackend backend, string away, Vector3 position, Vector3 linear, Vector3 angular, Quaternion orientation, uint body, uint parked)
    {
        object prim = RuntimeHelpers.GetUninitializedObject(primType);
        SetField(prim, "_module", scene);
        SetField(prim, "_backend", backend);
        SetField(prim, "_awayLock", new object());
        SetField(prim, "_kinLock", new object());
        SetField(prim, "_body", new BodyId(body));
        SetField(prim, "_parkedBody", new BodyId(parked));
        SetField(prim, "_isPhysical", true);
        SetField(prim, "_position", position);
        SetField(prim, "_velocity", linear);
        SetField(prim, "_rotationalVelocity", angular);
        SetField(prim, "_orientation", orientation);
        FieldInfo awayField = Field(primType, "_away");
        awayField.SetValue(prim, Enum.Parse(awayField.FieldType, away));
        return prim;
    }

    static void SetRegion(JoltScene scene, int regionX, int regionY)
    {
        SetField(scene, "_regionSizeX", regionX);
        SetField(scene, "_regionSizeY", regionY);
        if ((int)Prop(scene, "RegionSizeX") != regionX || (int)Prop(scene, "RegionSizeY") != regionY)
            throw new InvalidOperationException("region size was not stored");
    }

    static Pose Read(object prim, RecordingBackend backend, string threw)
    {
        bool removed = backend.RemovedBodies.Count > 0;
        if (backend.RemovedBodies.Count > 1)
            throw new InvalidOperationException("crossing removed more than one body");
        return new Pose(
            VectorField(prim, "_position"),
            VectorField(prim, "_velocity"),
            VectorField(prim, "_rotationalVelocity"),
            QuatField(prim, "_orientation"),
            Field(prim.GetType(), "_away").GetValue(prim).ToString(),
            BodyValue(prim, "_body"),
            BodyValue(prim, "_parkedBody"),
            removed,
            threw,
            backend.RebuildRequests);
    }

    static string PoseText(string prefix, Pose pose)
    {
        var text = new StringBuilder();
        text.Append(prefix).Append("_position ").Append(Vec3(pose.Position)).Append('\n');
        text.Append(prefix).Append("_linear ").Append(Vec3(pose.Linear)).Append('\n');
        text.Append(prefix).Append("_angular ").Append(Vec3(pose.Angular)).Append('\n');
        text.Append(prefix).Append("_orientation ").Append(Quat(pose.Orientation)).Append('\n');
        text.Append(prefix).Append("_away ").Append(pose.Away).Append('\n');
        text.Append(prefix).Append("_body ").Append(pose.Body.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append(prefix).Append("_parked ").Append(pose.Parked.ToString(CultureInfo.InvariantCulture)).Append('\n');
        return text.ToString();
    }

    static string Vec3(Vector3 value) => Bits(value.X) + " " + Bits(value.Y) + " " + Bits(value.Z);

    static string Quat(Quaternion value) => Bits(value.X) + " " + Bits(value.Y) + " " + Bits(value.Z) + " " + Bits(value.W);

    static string Bits(float value) => BitConverter.SingleToInt32Bits(value).ToString("X8", CultureInfo.InvariantCulture);

    static string Hex(byte[] bytes)
    {
        var text = new StringBuilder(bytes.Length * 2);
        foreach (byte b in bytes)
            text.Append(b.ToString("X2", CultureInfo.InvariantCulture));
        return text.ToString();
    }

    static Vector3 VectorField(object target, string name) => (Vector3)Field(target.GetType(), name).GetValue(target);

    static Quaternion QuatField(object target, string name) => (Quaternion)Field(target.GetType(), name).GetValue(target);

    static uint BodyValue(object target, string name)
    {
        object value = Field(target.GetType(), name).GetValue(target);
        return (uint)value.GetType().GetField("Value").GetValue(value);
    }

    static void Invoke(object target, string name, object[] args)
    {
        MethodInfo method = target.GetType().GetMethod(name, BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic)
            ?? throw new InvalidOperationException("missing method " + name);
        try
        {
            method.Invoke(target, args);
        }
        catch (TargetInvocationException exception)
        {
            throw exception.InnerException ?? exception;
        }
    }

    static void SetField(object target, string name, object value)
    {
        Field(target.GetType(), name).SetValue(target, value);
    }

    static object Prop(object target, string name)
    {
        PropertyInfo property = target.GetType().GetProperty(name, BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic)
            ?? throw new InvalidOperationException("missing property " + name);
        return property.GetValue(target);
    }

    static FieldInfo Field(Type type, string name)
    {
        return type.GetField(name, BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.Static)
            ?? throw new InvalidOperationException("missing field " + name);
    }

    readonly struct Pose
    {
        internal readonly Vector3 Position;
        internal readonly Vector3 Linear;
        internal readonly Vector3 Angular;
        internal readonly Quaternion Orientation;
        internal readonly string Away;
        internal readonly uint Body;
        internal readonly uint Parked;
        internal readonly bool Removed;
        internal readonly string Threw;
        internal readonly int Rebuilds;

        internal Pose(Vector3 position, Vector3 linear, Vector3 angular, Quaternion orientation, string away, uint body, uint parked, bool removed, string threw, int rebuilds)
        {
            Position = position;
            Linear = linear;
            Angular = angular;
            Orientation = orientation;
            Away = away;
            Body = body;
            Parked = parked;
            Removed = removed;
            Threw = threw;
            Rebuilds = rebuilds;
        }

        internal float[] Words()
        {
            return new[]
            {
                Position.X, Position.Y, Position.Z,
                Linear.X, Linear.Y, Linear.Z,
                Angular.X, Angular.Y, Angular.Z,
                Orientation.X, Orientation.Y, Orientation.Z, Orientation.W,
            };
        }
    }
}
