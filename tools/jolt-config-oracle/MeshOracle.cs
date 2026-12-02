// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// Calls pinned CreateMeshFromPrimMesher, which decodes a mesh asset in
// GenerateCoordsAndFacesFromPrimMeshData (Meshmerizer.cs 418-446, 506-543
// and 581-617). Mesh.cs holds the triangles and the convex lists. The blocks
// in one asset have different geometry. No body is cooked.

using System.Globalization;
using System.IO.Compression;
using System.Reflection;
using System.Text;
using OpenMetaverse;
using OpenMetaverse.StructuredData;
using OpenSim.Framework;
using OpenSim.Region.PhysicsModules.Meshing;

namespace Ferroan.JoltConfigOracle;

static class MeshOracle
{
    internal static string Capture()
    {
        string first = Read();
        string second = Read();
        if (first != second)
            throw new InvalidOperationException("mesh decode differed between two reads");
        return first;
    }

    static string Read()
    {
        var text = new StringBuilder();
        text.Append("format 1\n");
        text.Append("method CreateMeshFromPrimMesher\n");
        text.Append("decode Meshmerizer.cs 418-446\n");
        text.Append("decode Meshmerizer.cs 506-543\n");
        text.Append("decode Meshmerizer.cs 581-617\n");
        text.Append("holder Mesh.cs\n");
        text.Append("triangles scaled\n");
        text.Append("convex unscaled\n");
        text.Append("native not_called\n");

        Vector3 size = new Vector3(2f, 3f, 4f);
        byte[] shape = Compress(TriangleArray(1f));
        byte[] physicsMesh = Compress(TriangleArray(2f));
        byte[] medium = Compress(TriangleArray(3f));
        byte[] high = Compress(TriangleArray(4f));
        byte[] convex = Compress(Convex(true, new byte[] { 1, 2 }, new ushort[]
        {
            0, 0, 0, 65535, 0, 0, 0, 0, 65535,
        }, new ushort[] { 1000, 2000, 3000 }));
        byte[] collapsed = Compress(CollapsedArray());
        byte[] skipped = Compress(SkippedArray());
        byte[] notArray = Compress(new OSDMap());
        byte[] bareConvex = Compress(Convex(false, new byte[] { 2 }, new ushort[]
        {
            0, 0, 0, 65535, 65535, 65535,
        }, new ushort[] { 32768, 32768, 32768 }));
        byte[] wide = Compress(Convex(true, new byte[] { 0 }, WidePositions(), null));

        Case(text, "physics-shape", size, Join(
            ("physics_shape", shape),
            ("physics_mesh", physicsMesh),
            ("medium_lod", medium),
            ("high_lod", high),
            ("physics_convex", convex)));
        Case(text, "physics-mesh", size, Join(
            ("physics_mesh", physicsMesh),
            ("medium_lod", medium),
            ("high_lod", high),
            ("physics_convex", convex)));
        Case(text, "medium-lod", size, Join(
            ("medium_lod", medium),
            ("high_lod", high)));
        Case(text, "high-lod", size, Join(("high_lod", high)));
        Case(text, "convex-only", size, Join(("physics_convex", convex)));
        Case(text, "empty", size, Array.Empty<byte>());
        Case(text, "not-map", size, OSDParser.SerializeLLSDBinary(OSD.FromBoolean(true)));
        Case(text, "bad-header", size, new byte[] { 1 });
        Case(text, "bad-size", size, HeaderOnly(0, 0));
        // The guard is offset + headerEnd < 0. A raw offset of -1 is still
        // past the start once the header length is added, and BlockCopy then
        // throws. This offset stays negative after that add.
        Case(text, "bad-offset", size, HeaderOnly(-1_000_000, 4));
        Case(text, "bad-deflate", size, Join(("physics_shape", new byte[] { 0, 0, 0, 0 })));
        Case(text, "bad-convex", size, Join(
            ("physics_shape", shape),
            ("physics_convex", new byte[] { 0, 0, 0, 0 })));
        Case(text, "no-geometry", size, Join(("physics_shape", skipped)));
        Case(text, "two-submeshes", size, Join(("physics_shape", Compress(TwoSubmeshes()))));
        Case(text, "collapsed", size, Join(("physics_shape", collapsed)));
        Case(text, "not-array", size, Join(
            ("physics_shape", notArray),
            ("physics_convex", convex)));
        Case(text, "default-domain", size, Join(
            ("high_lod", high),
            ("physics_convex", bareConvex)));
        Case(text, "hull-zero", size, Join(
            ("high_lod", high),
            ("physics_convex", wide)));
        byte[] triangle = Compress(TriangleArray(1f));
        Case(text, "offset-string", size, OffsetEncoded(OSD.FromString("12"), triangle));
        Case(text, "offset-real", size, OffsetEncoded(OSD.FromReal(11.5), triangle));
        // Invariant Double.TryParse accepts the thousands separator, then Floor.
        // Group width is not fixed: "1,02,4" is the same integer as "1,024".
        Case(text, "offset-grouped", size, OffsetEncoded(OSD.FromString("1,024"), triangle));
        Case(text, "offset-irregular", size, OffsetEncoded(OSD.FromString("1,02,4"), triangle));
        // U+00A0 is not numeric whitespace, so AsInteger is 0 and the triangle
        // sits against the header. A trailing NUL is still parsed, then floored.
        Case(text, "offset-nbsp", size, OffsetEncoded(OSD.FromString("\u00A01,024"), triangle));
        Case(text, "offset-nul", size, OffsetEncoded(OSD.FromString("1,024\0"), triangle));
        return text.ToString();
    }

    static void Case(StringBuilder text, string name, Vector3 size, byte[] asset)
    {
        text.Append("\ncase ").Append(name).Append('\n');
        text.Append("size ").Append(FloatBits(size.X)).Append(' ');
        text.Append(FloatBits(size.Y)).Append(' ').Append(FloatBits(size.Z)).Append('\n');
        text.Append("asset");
        if (asset.Length > 0)
        {
            text.Append(' ');
            text.Append(Convert.ToHexString(asset));
        }
        text.Append('\n');
        try
        {
            WriteMesh(text, Decode(size, asset));
        }
        catch (Exception exception)
        {
            throw new InvalidOperationException("case " + name, exception);
        }
    }

    static Mesh Decode(Vector3 size, byte[] asset)
    {
        Type type = typeof(Meshmerizer);
        object mesher = Activator.CreateInstance(type)
            ?? throw new InvalidOperationException("Meshmerizer has no instance");
        FieldInfo flag = type.GetField("useMeshiesPhysicsMesh", BindingFlags.Instance | BindingFlags.NonPublic)
            ?? throw new InvalidOperationException("useMeshiesPhysicsMesh is missing");
        if (!(bool)flag.GetValue(mesher))
            throw new InvalidOperationException("useMeshiesPhysicsMesh is not true");
        MethodInfo method = type.GetMethod("CreateMeshFromPrimMesher", BindingFlags.Instance | BindingFlags.NonPublic)
            ?? throw new InvalidOperationException("CreateMeshFromPrimMesher is missing");
        if (!method.IsPrivate || method.GetParameters().Length != 4)
            throw new InvalidOperationException("CreateMeshFromPrimMesher changed");
        var shape = new PrimitiveBaseShape();
        shape.SculptEntry = true;
        shape.SculptType = (byte)SculptType.Mesh;
        shape.SculptData = asset;
        try
        {
            return (Mesh)method.Invoke(mesher, new object[] { "asset", shape, size, 0f });
        }
        catch (TargetInvocationException exception)
        {
            throw exception.InnerException ?? exception;
        }
    }

    static void WriteMesh(StringBuilder text, Mesh mesh)
    {
        if (mesh == null)
        {
            text.Append("result none\n");
            return;
        }
        text.Append("result mesh\n");
        float[] verts = mesh.getVertexListAsFloat();
        int[] indices = mesh.getIndexListAsInt();
        if (verts.Length % 3 != 0 || indices.Length % 3 != 0)
            throw new InvalidOperationException("mesh vertex list is not triangles");
        for (int i = 0; i < indices.Length; i += 3)
        {
            text.Append("tri");
            for (int corner = 0; corner < 3; corner++)
            {
                int index = indices[i + corner];
                int slot = index * 3;
                if (index < 0 || slot < 0 || slot + 2 >= verts.Length)
                    throw new InvalidOperationException("triangle index is outside the vertex list");
                text.Append(' ').Append(FloatBits(verts[slot]));
                text.Append(' ').Append(FloatBits(verts[slot + 1]));
                text.Append(' ').Append(FloatBits(verts[slot + 2]));
            }
            text.Append('\n');
        }
        if (mesh.ConvexHulls != null)
        {
            foreach (System.Collections.Generic.List<Vector3> hull in mesh.ConvexHulls)
            {
                text.Append("hull\n");
                foreach (Vector3 point in hull)
                    WritePoint(text, point);
            }
        }
        if (mesh.BoundingHull != null)
        {
            text.Append("bounds\n");
            foreach (Vector3 point in mesh.BoundingHull)
                WritePoint(text, point);
        }
    }

    static void WritePoint(StringBuilder text, Vector3 point)
    {
        text.Append("v ").Append(FloatBits(point.X)).Append(' ');
        text.Append(FloatBits(point.Y)).Append(' ').Append(FloatBits(point.Z)).Append('\n');
    }

    static string FloatBits(float value)
        => BitConverter.SingleToInt32Bits(value).ToString("X8", CultureInfo.InvariantCulture);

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

    static byte[] HeaderOnly(int offset, int size)
    {
        var header = new OSDMap();
        var block = new OSDMap();
        block["offset"] = OSD.FromInteger(offset);
        block["size"] = OSD.FromInteger(size);
        header["physics_shape"] = block;
        return OSDParser.SerializeLLSDBinary(header);
    }

    static byte[] OffsetEncoded(OSD offset, byte[] payload)
    {
        int where = offset.AsInteger();
        if (where < 0)
            throw new InvalidOperationException("offset fixture landed before the header");
        var header = new OSDMap();
        var block = new OSDMap();
        block["offset"] = offset;
        block["size"] = OSD.FromInteger(payload.Length);
        header["physics_shape"] = block;
        byte[] head = OSDParser.SerializeLLSDBinary(header);
        var all = new byte[head.Length + where + payload.Length];
        Buffer.BlockCopy(head, 0, all, 0, head.Length);
        Buffer.BlockCopy(payload, 0, all, head.Length + where, payload.Length);
        return all;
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
        array.Add(Triangle(domainMax, new ushort[] { 0, 0, 0, 65535, 0, 0, 0, 65535, 0 }, new ushort[] { 0, 1, 2 }));
        return array;
    }

    static OSDArray TwoSubmeshes()
    {
        var array = new OSDArray();
        array.Add(Triangle(1f, new ushort[] { 0, 0, 0, 65535, 0, 0, 0, 65535, 0 }, new ushort[] { 0, 1, 2 }));
        array.Add(Triangle(5f, new ushort[] { 0, 0, 0, 65535, 0, 0, 0, 65535, 0 }, new ushort[] { 0, 1, 2 }));
        return array;
    }

    static OSDArray CollapsedArray()
    {
        var array = new OSDArray();
        array.Add(Triangle(1f,
            new ushort[] { 0, 0, 0, 65535, 0, 0, 0, 65535, 0 },
            new ushort[] { 0, 0, 1, 0, 1, 2 }));
        return array;
    }

    static OSDArray SkippedArray()
    {
        var array = new OSDArray();
        var empty = new OSDMap();
        empty["NoGeometry"] = OSD.FromBoolean(true);
        array.Add(empty);
        array.Add(Triangle(1f, new ushort[] { 0, 0, 0, 65535, 0, 0, 0, 65535, 0 }, new ushort[] { 0, 1, 2 }));
        return array;
    }

    static OSDMap Triangle(float domainMax, ushort[] positions, ushort[] corners)
    {
        var map = new OSDMap();
        var domain = new OSDMap();
        domain["Min"] = new Vector3(0f, 0f, 0f);
        domain["Max"] = new Vector3(domainMax, domainMax, domainMax);
        map["PositionDomain"] = domain;
        map["Position"] = OSD.FromBinary(Pack(positions));
        map["TriangleList"] = OSD.FromBinary(Pack(corners));
        return map;
    }

    static OSD Convex(bool domain, byte[] hullList, ushort[] positions, ushort[] bounding)
    {
        var map = new OSDMap();
        if (domain)
        {
            map["Min"] = new Vector3(0f, 0f, 0f);
            map["Max"] = new Vector3(1f, 1f, 1f);
        }
        if (bounding != null)
            map["BoundingVerts"] = OSD.FromBinary(Pack(bounding));
        map["HullList"] = OSD.FromBinary(hullList);
        map["Positions"] = OSD.FromBinary(Pack(positions));
        return map;
    }

    static ushort[] WidePositions()
    {
        var positions = new ushort[256 * 3];
        for (int i = 0; i < 256; i++)
        {
            positions[i * 3] = (ushort)i;
            positions[i * 3 + 1] = 1;
            positions[i * 3 + 2] = 2;
        }
        return positions;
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
