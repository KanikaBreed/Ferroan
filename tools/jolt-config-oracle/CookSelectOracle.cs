// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// Calls pinned CookMeshShape (JoltScene.cs 1282-1366) through CookPrimShape
// (1203-1276) and records the backend calls. CookMeshShapeCore is 1546-1722.
// CookHullList is 1972-2040. SharedShapeKey is 1751-1771. The small-mesh box
// is 1556-1562. HonourConvexMesh is JoltConfig.cs 106-108, read by
// JoltPrim.CookAsHull (253-254) and UseHullList (262). A prim of cells is not
// cooked: that choice reads a cooked volume. No body is created and
// Foundation.Init is not called.

using System.Globalization;
using System.IO.Compression;
using System.Reflection;
using System.Runtime.CompilerServices;
using System.Text;
using OpenMetaverse;
using OpenMetaverse.StructuredData;
using OpenSim.Framework;
using OpenSim.Region.PhysicsModules.Jolt;
using OpenSim.Region.PhysicsModules.Jolt.Backend;
using OpenSim.Region.PhysicsModules.Meshing;

namespace Ferroan.JoltConfigOracle;

static class CookSelectOracle
{
    static readonly UUID HullAsset = new UUID("11111111-1111-1111-1111-111111111111");
    static readonly UUID OneAsset = new UUID("33333333-3333-3333-3333-333333333333");
    static readonly UUID TriAsset = new UUID("22222222-2222-2222-2222-222222222222");

    internal static string Capture()
    {
        string first = Read();
        string second = Read();
        if (first != second)
            throw new InvalidOperationException("cook selection differed between two reads");
        return first;
    }

    static string Read()
    {
        byte[] triangle = Compress(TriangleArray(1f));
        byte[] twoHulls = Join(
            ("physics_shape", triangle),
            ("physics_convex", Compress(Convex(new byte[] { 4, 4 }, TetraPair()))));
        byte[] oneHull = Join(
            ("physics_shape", triangle),
            ("physics_convex", Compress(Convex(new byte[] { 4 }, Tetra()))));
        byte[] points = Join(("physics_shape", triangle));

        var text = new StringBuilder();
        text.Append("format 1\n");
        text.Append("method CookMeshShape\n");
        text.Append("source JoltScene.cs 1282-1366\n");
        text.Append("core JoltScene.cs 1546-1722\n");
        text.Append("hull_list JoltScene.cs 1972-2040\n");
        text.Append("key JoltScene.cs 1751-1771\n");
        text.Append("small JoltScene.cs 1556-1562\n");
        text.Append("honour JoltConfig.cs 106-108\n");
        text.Append("cook_as_hull JoltPrim.cs 253-254\n");
        text.Append("use_hull_list JoltPrim.cs 262\n");
        text.Append("share false\n");
        text.Append("native not_called\n");
        AppendKeys(text);

        var size = new Vector3(2f, 3f, 4f);
        var wider = new Vector3(4f, 6f, 8f);
        var tiny = new Vector3(0.04f, 0.04f, 0.04f);
        Cook(text, "hull-list", true, PhysShapeType.prim, SculptType.Mesh, false, size, twoHulls, HullAsset, "hulls(asset x2)");
        Cook(text, "hull-one", true, PhysShapeType.prim, SculptType.Mesh, false, size, oneHull, OneAsset, "hulls(asset x1)");
        Cook(text, "hull-list-wider", true, PhysShapeType.prim, SculptType.Mesh, false, wider, twoHulls, HullAsset, "hulls(asset x2)");
        Cook(text, "points-hull", true, PhysShapeType.prim, SculptType.Mesh, false, size, points, TriAsset, "hull(mesher)");
        Cook(text, "convex-type", true, PhysShapeType.convex, SculptType.Mesh, false, size, twoHulls, HullAsset, "hull(mesher)");
        Cook(text, "mesh-static", false, PhysShapeType.prim, SculptType.Mesh, false, size, points, TriAsset, "mesh(mesher)");
        Cook(text, "tiny-mesh", false, PhysShapeType.prim, SculptType.Mesh, false, tiny, points, TriAsset, "box(small mesh)");
        Cook(text, "sculpt-empty", false, PhysShapeType.prim, SculptType.Sphere, false, size, Array.Empty<byte>(), UUID.Zero, "bbox(fallback)");
        Cook(text, "honour-off", false, PhysShapeType.convex, SculptType.Mesh, false, size, points, TriAsset, "mesh(mesher)");
        Cook(text, "honour-on", false, PhysShapeType.convex, SculptType.Mesh, true, size, points, TriAsset, "hull(mesher)");
        var oneTriangle = Triangle(1f);
        oneTriangle["TriangleList"] = OSD.FromBinary(Pack(new ushort[] { 0, 1, 2 }));
        var faces = new OSDArray { oneTriangle };
        var singleFace = Join(("physics_shape", Compress(faces)),
            ("physics_convex", Compress(Convex(new byte[] { 4 }, Tetra()))));
        Cook(text, "triangle-with-hull", true, PhysShapeType.prim, SculptType.Mesh, false, size, singleFace, new UUID("44444444-4444-4444-4444-444444444444"), "bbox(fallback)");
        var tooMany = Join(("physics_shape", triangle),
            ("physics_convex", Compress(Convex(Enumerable.Repeat((byte)4, 257).ToArray(),
                Enumerable.Range(0, 257).SelectMany(_ => Tetra()).ToArray()))));
        Cook(text, "257-hulls", true, PhysShapeType.prim, SculptType.Mesh, false, size, tooMany, new UUID("55555555-5555-5555-5555-555555555555"), "hull(mesher)");
        Cook(text, "mixed-hulls", true, PhysShapeType.prim, SculptType.Mesh, false, size, twoHulls, HullAsset, "hulls(asset x1)", 1);
        Cook(text, "refused-hulls", true, PhysShapeType.prim, SculptType.Mesh, false, size, twoHulls, HullAsset, "hull(mesher)", 2);
        Cook(text, "refused-compound", true, PhysShapeType.prim, SculptType.Mesh, false, size, twoHulls, HullAsset, "hull(mesher)", 0, true);
        text.Append("\ncase prim-cells\n");
        text.Append("volume-selected, waits on NS3\n");
        text.Append("calls 0\n");
        return text.ToString();
    }

    static void AppendKeys(StringBuilder text)
    {
        var size = new Vector3(2f, 3f, 4f);
        var wider = new Vector3(4f, 6f, 8f);
        text.Append("key_asset ").Append(HullAsset.ToString()).Append('\n');
        text.Append("key_size_a ").Append(Bits(size.X)).Append(' ').Append(Bits(size.Y)).Append(' ').Append(Bits(size.Z)).Append('\n');
        text.Append("key_size_b ").Append(Bits(wider.X)).Append(' ').Append(Bits(wider.Y)).Append(' ').Append(Bits(wider.Z)).Append('\n');
        text.Append("key_same ").Append(KeyEqual(HullAsset, size, size, "Mesh", "Mesh") ? "1" : "0").Append('\n');
        text.Append("key_size ").Append(KeyEqual(HullAsset, size, wider, "Mesh", "Mesh") ? "1" : "0").Append('\n');
        text.Append("key_mode ").Append(KeyEqual(HullAsset, size, size, "Mesh", "Hull") ? "1" : "0").Append('\n');
        text.Append("key_list ").Append(KeyEqual(HullAsset, size, size, "Hull", "HullList") ? "1" : "0").Append('\n');
    }

    static bool KeyEqual(UUID asset, Vector3 leftSize, Vector3 rightSize, string leftKind, string rightKind)
    {
        Type scene = typeof(JoltScene);
        Type keyType = scene.GetNestedType("SharedShapeKey", BindingFlags.NonPublic)
            ?? throw new InvalidOperationException("SharedShapeKey is missing");
        Type kindType = scene.GetNestedType("SharedShapeKind", BindingFlags.NonPublic)
            ?? throw new InvalidOperationException("SharedShapeKind is missing");
        ConstructorInfo ctor = null;
        foreach (ConstructorInfo candidate in keyType.GetConstructors(BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic))
        {
            ParameterInfo[] parameters = candidate.GetParameters();
            if (parameters.Length == 4 && parameters[0].ParameterType == typeof(UUID) && parameters[2].ParameterType == kindType)
                ctor = candidate;
        }
        if (ctor == null)
            throw new InvalidOperationException("SharedShapeKey constructor was not found");
        object left = ctor.Invoke(new object[] { asset, leftSize, Enum.Parse(kindType, leftKind), null });
        object right = ctor.Invoke(new object[] { asset, rightSize, Enum.Parse(kindType, rightKind), null });
        MethodInfo equals = keyType.GetMethod("Equals", BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic, new[] { keyType })
            ?? throw new InvalidOperationException("SharedShapeKey.Equals is missing");
        return (bool)equals.Invoke(left, new[] { right });
    }

    static void Cook(StringBuilder text, string name, bool bodyPhysical, PhysShapeType shapeType, SculptType sculpt,
        bool honour, Vector3 size, byte[] asset, UUID texture, string expectKind, int refuseConvex = 0, bool refuseCompound = false)
    {
        var scene = new JoltScene();
        object config = typeof(JoltScene).GetField("_joltConfig", BindingFlags.Instance | BindingFlags.NonPublic).GetValue(scene)
            ?? throw new InvalidOperationException("JoltConfig is missing");
        config.GetType().GetField("HonourConvexMesh").SetValue(config, honour);
        object mesher = Activator.CreateInstance(typeof(Meshmerizer))
            ?? throw new InvalidOperationException("Meshmerizer has no instance");
        typeof(JoltScene).GetField("m_mesher", BindingFlags.Instance | BindingFlags.NonPublic).SetValue(scene, mesher);

        var pbs = new PrimitiveBaseShape();
        pbs.SculptEntry = true;
        pbs.SculptType = (byte)sculpt;
        pbs.SculptData = asset;
        pbs.SculptTexture = texture;

        Type primType = typeof(JoltScene).Assembly.GetType("OpenSim.Region.PhysicsModules.Jolt.JoltPrim")
            ?? throw new InvalidOperationException("JoltPrim is missing");
        object prim = RuntimeHelpers.GetUninitializedObject(primType);
        Set(prim, "_isPhysical", bodyPhysical);
        Set(prim, "_shapeType", (byte)shapeType);
        Set(prim, "_pbs", pbs);
        Set(prim, "_module", scene);
        bool cookAsHull = (bool)primType.GetProperty("CookAsHull", BindingFlags.Instance | BindingFlags.NonPublic).GetValue(prim);
        bool useHullList = (bool)primType.GetProperty("UseHullList", BindingFlags.Instance | BindingFlags.NonPublic).GetValue(prim);

        var backend = new RecordingBackend { RecordCook = true, RefuseConvex = refuseConvex, RefuseCompound = refuseCompound };
        object[] args =
        {
            backend, pbs, size, cookAsHull,
            default(System.Numerics.Quaternion), null, 0, 0d,
            (bool?)bodyPhysical, useHullList, false,
        };
        ShapeId cooked;
        try
        {
            cooked = (ShapeId)CookMethod().Invoke(scene, args);
        }
        catch (TargetInvocationException exception)
        {
            throw new InvalidOperationException(name + " CookPrimShape threw: " + (exception.InnerException ?? exception).Message, exception);
        }
        string kind = (string)args[5];
        int hulls = (int)args[6];
        if (kind != expectKind)
            throw new InvalidOperationException(name + " kind " + kind + " != " + expectKind);
        if (backend.CookLog.Exists(line => line.StartsWith("call scaled", StringComparison.Ordinal)))
            throw new InvalidOperationException(name + " scaled a shared shape");

        text.Append("\ncase ").Append(name).Append('\n');
        text.Append("body_physical ").Append(bodyPhysical ? "true" : "false").Append('\n');
        text.Append("shape ").Append(shapeType.ToString()).Append('\n');
        text.Append("sculpt ").Append(sculpt.ToString()).Append('\n');
        text.Append("honour ").Append(honour ? "true" : "false").Append('\n');
        text.Append("size ").Append(Bits(size.X)).Append(' ').Append(Bits(size.Y)).Append(' ').Append(Bits(size.Z)).Append('\n');
        if (refuseConvex > 0) text.Append("refuse_convex ").Append(refuseConvex).Append('\n');
        if (refuseCompound) text.Append("refuse_compound true\n");
        text.Append("asset");
        if (asset.Length > 0)
            text.Append(' ').Append(Convert.ToHexString(asset));
        text.Append('\n');
        text.Append("cook_as_hull ").Append(cookAsHull ? "true" : "false").Append('\n');
        text.Append("use_hull_list ").Append(useHullList ? "true" : "false").Append('\n');
        text.Append("kind ").Append(kind).Append('\n');
        text.Append("hull_count ").Append(hulls.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("shape_id ").Append(cooked.Value.ToString(CultureInfo.InvariantCulture)).Append('\n');
        foreach (string line in backend.CookLog)
            text.Append(line).Append('\n');
    }

    static void Set(object target, string name, object value)
    {
        FieldInfo field = target.GetType().GetField(name, BindingFlags.Instance | BindingFlags.NonPublic)
            ?? throw new InvalidOperationException(name + " is missing");
        field.SetValue(target, value);
    }

    static MethodInfo CookMethod()
    {
        MethodInfo found = null;
        foreach (MethodInfo method in typeof(JoltScene).GetMethods(BindingFlags.Instance | BindingFlags.NonPublic))
        {
            if (method.Name != "CookPrimShape" || method.GetParameters().Length != 11)
                continue;
            if (found != null)
                throw new InvalidOperationException("more than one CookPrimShape with 11 parameters");
            found = method;
        }
        if (found == null)
            throw new InvalidOperationException("CookPrimShape was not found");
        return found;
    }

    static string Bits(float value)
        => BitConverter.SingleToInt32Bits(value).ToString("X8", CultureInfo.InvariantCulture);

    static ushort[] Tetra()
        => new ushort[]
        {
            0, 0, 0, 65535, 0, 0, 0, 65535, 0, 0, 0, 65535,
        };

    static ushort[] TetraPair()
    {
        var values = new ushort[24];
        ushort[] first = Tetra();
        for (int i = 0; i < first.Length; i++)
            values[i] = first[i];
        values[12] = 65535; values[13] = 65535; values[14] = 65535;
        values[15] = 0; values[16] = 65535; values[17] = 65535;
        values[18] = 65535; values[19] = 0; values[20] = 65535;
        values[21] = 65535; values[22] = 65535; values[23] = 0;
        return values;
    }

    static byte[] Join(params (string Key, byte[] Payload)[] parts)
    {
        var header = new OSDMap();
        int cursor = 0;
        foreach ((string key, byte[] payload) in parts)
        {
            var block = new OSDMap();
            block["offset"] = OSD.FromInteger(cursor);
            block["size"] = OSD.FromInteger(payload.Length);
            header[key] = block;
            cursor += payload.Length;
        }
        byte[] head = OSDParser.SerializeLLSDBinary(header);
        var all = new MemoryStream();
        all.Write(head);
        foreach ((string _, byte[] payload) in parts)
            all.Write(payload);
        return all.ToArray();
    }

    static byte[] Compress(OSD value)
    {
        byte[] raw = OSDParser.SerializeLLSDBinary(value);
        var payload = new MemoryStream();
        payload.WriteByte(0x78);
        payload.WriteByte(0x9C);
        using (var deflate = new DeflateStream(payload, CompressionLevel.Fastest, leaveOpen: true))
            deflate.Write(raw, 0, raw.Length);
        return payload.ToArray();
    }

    static OSDArray TriangleArray(float domainMax)
    {
        var array = new OSDArray();
        array.Add(Triangle(domainMax));
        return array;
    }

    static OSDMap Triangle(float domainMax)
    {
        var map = new OSDMap();
        var domain = new OSDMap();
        domain["Min"] = new Vector3(0f, 0f, 0f);
        domain["Max"] = new Vector3(domainMax, domainMax, domainMax);
        map["PositionDomain"] = domain;
        map["Position"] = OSD.FromBinary(Pack(new ushort[]
        {
            0, 0, 0, 65535, 0, 0, 0, 65535, 0, 0, 0, 65535,
        }));
        map["TriangleList"] = OSD.FromBinary(Pack(new ushort[] { 0, 1, 2, 0, 2, 3 }));
        return map;
    }

    static OSD Convex(byte[] hullList, ushort[] positions)
    {
        var map = new OSDMap();
        map["Min"] = new Vector3(0f, 0f, 0f);
        map["Max"] = new Vector3(1f, 1f, 1f);
        map["HullList"] = OSD.FromBinary(hullList);
        map["Positions"] = OSD.FromBinary(Pack(positions));
        return map;
    }

    static byte[] Pack(ushort[] values)
    {
        var bytes = new byte[values.Length * 2];
        for (int i = 0; i < values.Length; i++)
        {
            bytes[i * 2] = (byte)values[i];
            bytes[i * 2 + 1] = (byte)(values[i] >> 8);
        }
        return bytes;
    }
}
