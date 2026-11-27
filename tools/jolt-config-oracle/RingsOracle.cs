// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// Calls pinned TryGetPrimProfileRings (Meshmerizer.cs 786-814) for one
// straight cut box, and PrimMesh.ExtrudeLinear (PrimMesher.cs 2196, Extrude
// at 1703) for the indexed triangles. The profile cut is ProfileBegin 9375,
// the value CreateMesh uses for a box with a cut. No body is cooked.

using System.Globalization;
using System.Security.Cryptography;
using System.Text;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Region.PhysicsModules.Meshing;
using OpenSim.Region.PhysicsModules.Meshing.PrimMesher;
using OpenSim.Region.PhysicsModules.SharedBase;

namespace Ferroan.JoltConfigOracle;

static class RingsOracle
{
    internal static string Capture()
    {
        string first = Read();
        string second = Read();
        if (first != second)
            throw new InvalidOperationException("cut box rings differed between two reads");
        return first;
    }

    static string Read()
    {
        PrimitiveBaseShape shape = PrimitiveBaseShape.CreateBox();
        shape.ProfileBegin = 9375;
        Vector3 size = new Vector3(2f, 3f, 4f);
        const float lod = (float)LevelOfDetail.Medium;

        var mesher = new Meshmerizer();
        if (!mesher.TryGetPrimProfileRings("cut-box", shape, size, lod, out PrimProfileRings rings))
            throw new InvalidOperationException("cut box rings failed");

        PrimMesh mesh = ExtrudeCutBox(shape);
        mesh.Scale(size.X, size.Y, size.Z);
        if (mesh.coords.Count != rings.Vertices.Count)
            throw new InvalidOperationException("cut box vertex count differs");
        for (int i = 0; i < mesh.coords.Count; i++)
        {
            Coord coord = mesh.coords[i];
            Vector3 vertex = rings.Vertices[i];
            if (Bits(coord.X) != Bits(vertex.X) || Bits(coord.Y) != Bits(vertex.Y) || Bits(coord.Z) != Bits(vertex.Z))
                throw new InvalidOperationException("cut box vertex " + i.ToString(CultureInfo.InvariantCulture) + " differs");
        }
        if (rings.ProfileAngles.Count != mesh.ProfileVertexAngles.Count
            || rings.LayerTurns.Count != mesh.LayerTurns.Count
            || rings.LayerTwists.Count != mesh.LayerTwists.Count)
            throw new InvalidOperationException("cut box ring lengths differ");
        for (int i = 0; i < rings.ProfileAngles.Count; i++)
        {
            if (Bits(rings.ProfileAngles[i]) != Bits(mesh.ProfileVertexAngles[i]))
                throw new InvalidOperationException("cut box profile angle differs");
        }
        for (int i = 0; i < rings.LayerTurns.Count; i++)
        {
            if (Bits(rings.LayerTurns[i]) != Bits(mesh.LayerTurns[i])
                || Bits(rings.LayerTwists[i]) != Bits(mesh.LayerTwists[i]))
                throw new InvalidOperationException("cut box path ring differs");
        }

        var text = new StringBuilder();
        text.Append("format 1\n");
        text.Append("method TryGetPrimProfileRings\n");
        text.Append("source Meshmerizer.cs 786-814\n");
        text.Append("source_extrude Meshmerizer.cs 821-911\n");
        text.Append("source_profile PrimMesher.cs 608\n");
        text.Append("source_angles PrimMesher.cs 503\n");
        text.Append("source_path PrimMesher.cs 1240\n");
        text.Append("source_mesh PrimMesher.cs 1453\n");
        text.Append("source_extrude_fn PrimMesher.cs 1703\n");
        text.Append("case cut-box\n");
        text.Append("winding v1 v2 v3\n");
        text.Append("bottom_cap flip v1 with v3\n");
        Line(text, "profile_begin", shape.ProfileBegin.ToString(CultureInfo.InvariantCulture));
        Line(text, "profile_end", shape.ProfileEnd.ToString(CultureInfo.InvariantCulture));
        Line(text, "path_begin", shape.PathBegin.ToString(CultureInfo.InvariantCulture));
        Line(text, "path_end", shape.PathEnd.ToString(CultureInfo.InvariantCulture));
        Line(text, "profile_curve", shape.ProfileCurve.ToString(CultureInfo.InvariantCulture));
        Line(text, "path_curve", shape.PathCurve.ToString(CultureInfo.InvariantCulture));
        Line(text, "hollow", shape.ProfileHollow.ToString(CultureInfo.InvariantCulture));
        text.Append("size ").Append(Hex(size.X)).Append(' ').Append(Hex(size.Y)).Append(' ').Append(Hex(size.Z)).Append('\n');
        text.Append("lod 16\n");
        Line(text, "layer_count", rings.LayerCount.ToString(CultureInfo.InvariantCulture));
        Line(text, "layer_vertex_count", rings.LayerVertexCount.ToString(CultureInfo.InvariantCulture));
        text.Append("has_centre ").Append(rings.HasCentreVertex ? "true" : "false").Append('\n');
        Line(text, "outer_vertex_count", rings.OuterVertexCount.ToString(CultureInfo.InvariantCulture));
        Line(text, "hollow_vertex_count", rings.HollowVertexCount.ToString(CultureInfo.InvariantCulture));
        text.Append("angles");
        for (int i = 0; i < rings.ProfileAngles.Count; i++)
            text.Append(' ').Append(Hex(rings.ProfileAngles[i]));
        text.Append('\n');
        text.Append("turns");
        for (int i = 0; i < rings.LayerTurns.Count; i++)
            text.Append(' ').Append(Hex(rings.LayerTurns[i]));
        text.Append('\n');
        text.Append("twists");
        for (int i = 0; i < rings.LayerTwists.Count; i++)
            text.Append(' ').Append(Hex(rings.LayerTwists[i]));
        text.Append('\n');
        Line(text, "vertex_count", rings.Vertices.Count.ToString(CultureInfo.InvariantCulture));
        text.Append("vertices\n");
        for (int i = 0; i < rings.Vertices.Count; i++)
        {
            Vector3 vertex = rings.Vertices[i];
            text.Append(Hex(vertex.X)).Append(' ').Append(Hex(vertex.Y)).Append(' ').Append(Hex(vertex.Z)).Append('\n');
        }
        Line(text, "face_count", mesh.faces.Count.ToString(CultureInfo.InvariantCulture));
        text.Append("faces\n");
        for (int i = 0; i < mesh.faces.Count; i++)
        {
            Face face = mesh.faces[i];
            text.Append(face.v1.ToString(CultureInfo.InvariantCulture));
            text.Append(' ').Append(face.v2.ToString(CultureInfo.InvariantCulture));
            text.Append(' ').Append(face.v3.ToString(CultureInfo.InvariantCulture));
            text.Append('\n');
        }
        text.Append("digest ").Append(Digest(rings, mesh)).Append('\n');
        text.Append("byte_order little-endian\n");
        return text.ToString();
    }

    /// <summary>
    /// The straight-box arm of ExtrudePrimShape (Meshmerizer.cs 821-911).
    /// </summary>
    static PrimMesh ExtrudeCutBox(PrimitiveBaseShape primShape)
    {
        float pathShearX = primShape.PathShearX < 128 ? (float)primShape.PathShearX * 0.01f : (float)(primShape.PathShearX - 256) * 0.01f;
        float pathShearY = primShape.PathShearY < 128 ? (float)primShape.PathShearY * 0.01f : (float)(primShape.PathShearY - 256) * 0.01f;
        float pathBegin = (float)primShape.PathBegin * 2.0e-5f;
        float pathEnd = 1.0f - (float)primShape.PathEnd * 2.0e-5f;
        float pathScaleX = (float)(primShape.PathScaleX - 100) * 0.01f;
        float pathScaleY = (float)(primShape.PathScaleY - 100) * 0.01f;
        float profileBegin = (float)primShape.ProfileBegin * 2.0e-5f;
        float profileEnd = 1.0f - (float)primShape.ProfileEnd * 2.0e-5f;
        float profileHollow = (float)primShape.ProfileHollow * 2.0e-5f;
        if (profileHollow > 0.95f)
            profileHollow = 0.95f;

        int sides = 4;
        if ((primShape.ProfileCurve & 0x07) == (byte)ProfileShape.EquilateralTriangle)
            sides = 3;
        else if ((primShape.ProfileCurve & 0x07) == (byte)ProfileShape.Circle
            || (primShape.ProfileCurve & 0x07) == (byte)ProfileShape.HalfCircle)
            throw new InvalidOperationException("cut box is a square profile");

        int hollowSides = sides;
        if (primShape.HollowShape == HollowShape.Circle || primShape.HollowShape == HollowShape.Square || primShape.HollowShape == HollowShape.Triangle)
            throw new InvalidOperationException("cut box hollow shape is Same");

        if (primShape.PathCurve != (byte)Extrusion.Straight)
            throw new InvalidOperationException("cut box path is straight");

        var primMesh = new PrimMesh(sides, profileBegin, profileEnd, profileHollow, hollowSides);
        primMesh.topShearX = pathShearX;
        primMesh.topShearY = pathShearY;
        primMesh.pathCutBegin = pathBegin;
        primMesh.pathCutEnd = pathEnd;
        primMesh.twistBegin = primShape.PathTwistBegin * 18 / 10;
        primMesh.twistEnd = primShape.PathTwist * 18 / 10;
        primMesh.taperX = pathScaleX;
        primMesh.taperY = pathScaleY;
        primMesh.ExtrudeLinear();
        return primMesh;
    }

    static string Digest(PrimProfileRings rings, PrimMesh mesh)
    {
        using SHA256 sha = SHA256.Create();
        var bytes = new List<byte>();
        for (int i = 0; i < rings.Vertices.Count; i++)
        {
            Vector3 vertex = rings.Vertices[i];
            bytes.AddRange(BitConverter.GetBytes(vertex.X));
            bytes.AddRange(BitConverter.GetBytes(vertex.Y));
            bytes.AddRange(BitConverter.GetBytes(vertex.Z));
        }
        for (int i = 0; i < rings.ProfileAngles.Count; i++)
            bytes.AddRange(BitConverter.GetBytes(rings.ProfileAngles[i]));
        for (int i = 0; i < rings.LayerTurns.Count; i++)
            bytes.AddRange(BitConverter.GetBytes(rings.LayerTurns[i]));
        for (int i = 0; i < rings.LayerTwists.Count; i++)
            bytes.AddRange(BitConverter.GetBytes(rings.LayerTwists[i]));
        for (int i = 0; i < mesh.faces.Count; i++)
        {
            Face face = mesh.faces[i];
            bytes.AddRange(BitConverter.GetBytes(face.v1));
            bytes.AddRange(BitConverter.GetBytes(face.v2));
            bytes.AddRange(BitConverter.GetBytes(face.v3));
        }
        return Convert.ToHexString(sha.ComputeHash(bytes.ToArray()));
    }

    static void Line(StringBuilder text, string key, string value)
    {
        text.Append(key).Append(' ').Append(value).Append('\n');
    }

    static string Hex(float value)
    {
        return unchecked((uint)BitConverter.SingleToInt32Bits(value)).ToString("X8", CultureInfo.InvariantCulture);
    }

    static uint Bits(float value)
    {
        return unchecked((uint)BitConverter.SingleToInt32Bits(value));
    }
}
