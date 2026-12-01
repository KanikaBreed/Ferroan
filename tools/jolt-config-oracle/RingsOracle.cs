// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// Calls pinned TryGetPrimProfileRings (Meshmerizer.cs 786-814) and private
// ExtrudePrimShape (Meshmerizer.cs 821) by reflection for one straight cut
// box. Faces are that mesh after Scale. The straight-box arm is not copied.
// The profile cut is ProfileBegin 9375. No body is cooked.

using System.Globalization;
using System.Reflection;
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

        PrimMesh mesh = ExtrudePinned(mesher, "cut-box", shape, lod);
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
    /// Uncut straight box, equilateral prism, and circle on a straight path.
    /// CreateCylinder is Square plus Curve1, a tube, and is not the cylinder case.
    /// </summary>
    internal static string CaptureStraight()
    {
        string first = ReadStraight();
        string second = ReadStraight();
        if (first != second)
            throw new InvalidOperationException("straight extrusions differed between two reads");
        return first;
    }

    static string ReadStraight()
    {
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
        text.Append("path linear\n");
        text.Append("winding v1 v2 v3\n");
        text.Append("bottom_cap flip v1 with v3\n");
        text.Append("cases 4\n");
        const float medium = (float)LevelOfDetail.Medium;
        const float high = (float)LevelOfDetail.High;
        AppendStraight(text, "box", StraightBox(), (byte)ProfileShape.Square, medium);
        AppendStraight(text, "prism", StraightPrism(), (byte)ProfileShape.EquilateralTriangle, medium);
        AppendStraight(text, "cylinder", StraightCylinder(), (byte)ProfileShape.Circle, medium);
        AppendStraight(text, "cylinder-high", StraightCylinder(), (byte)ProfileShape.Circle, high);
        return text.ToString();
    }

    static PrimitiveBaseShape StraightBox()
    {
        return PrimitiveBaseShape.CreateBox();
    }

    static PrimitiveBaseShape StraightPrism()
    {
        PrimitiveBaseShape shape = PrimitiveBaseShape.CreateBox();
        shape.ProfileCurve = (byte)ProfileShape.EquilateralTriangle;
        return shape;
    }

    static PrimitiveBaseShape StraightCylinder()
    {
        PrimitiveBaseShape shape = PrimitiveBaseShape.CreateBox();
        shape.ProfileCurve = (byte)ProfileShape.Circle;
        return shape;
    }

    static void AppendStraight(StringBuilder text, string name, PrimitiveBaseShape shape, byte profileCurve, float lod)
    {
        if (shape.ProfileCurve != profileCurve)
            throw new InvalidOperationException(name + " profile curve");
        if (shape.PathCurve != (byte)Extrusion.Straight)
            throw new InvalidOperationException(name + " path curve");
        if (shape.ProfileHollow != 0)
            throw new InvalidOperationException(name + " hollow");
        if (shape.PathScaleX != 100 || shape.PathScaleY != 100)
            throw new InvalidOperationException(name + " path scale");
        if (shape.ProfileBegin != 0 || shape.ProfileEnd != 0 || shape.PathBegin != 0 || shape.PathEnd != 0)
            throw new InvalidOperationException(name + " cut");

        Vector3 size = new Vector3(2f, 3f, 4f);
        var mesher = new Meshmerizer();
        if (!mesher.TryGetPrimProfileRings(name, shape, size, lod, out PrimProfileRings rings))
            throw new InvalidOperationException(name + " rings failed");
        PrimMesh mesh = ExtrudePinned(mesher, name, shape, lod);
        mesh.Scale(size.X, size.Y, size.Z);
        if (mesh.coords.Count != rings.Vertices.Count)
            throw new InvalidOperationException(name + " vertex count differs");
        for (int i = 0; i < mesh.coords.Count; i++)
        {
            Coord coord = mesh.coords[i];
            Vector3 vertex = rings.Vertices[i];
            if (Bits(coord.X) != Bits(vertex.X) || Bits(coord.Y) != Bits(vertex.Y) || Bits(coord.Z) != Bits(vertex.Z))
                throw new InvalidOperationException(name + " vertex differs");
        }

        text.Append("case ").Append(name).Append('\n');
        Line(text, "profile_begin", shape.ProfileBegin.ToString(CultureInfo.InvariantCulture));
        Line(text, "profile_end", shape.ProfileEnd.ToString(CultureInfo.InvariantCulture));
        Line(text, "path_begin", shape.PathBegin.ToString(CultureInfo.InvariantCulture));
        Line(text, "path_end", shape.PathEnd.ToString(CultureInfo.InvariantCulture));
        Line(text, "profile_curve", shape.ProfileCurve.ToString(CultureInfo.InvariantCulture));
        Line(text, "path_curve", shape.PathCurve.ToString(CultureInfo.InvariantCulture));
        Line(text, "hollow", shape.ProfileHollow.ToString(CultureInfo.InvariantCulture));
        text.Append("size ").Append(Hex(size.X)).Append(' ').Append(Hex(size.Y)).Append(' ').Append(Hex(size.Z)).Append('\n');
        text.Append("lod ").Append(((int)lod).ToString(CultureInfo.InvariantCulture)).Append('\n');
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
    }

    internal static string CaptureCircular()
    {
        string first = ReadCircular();
        string second = ReadCircular();
        if (first != second)
            throw new InvalidOperationException("circular extrusions differed between two reads");
        return first;
    }

    static string ReadCircular()
    {
        var text = new StringBuilder();
        text.Append("format 1\n");
        text.Append("method TryGetPrimProfileRings\n");
        text.Append("source Meshmerizer.cs 786-814\n");
        text.Append("source_extrude Meshmerizer.cs 919-947\n");
        text.Append("source_profile PrimMesher.cs 608\n");
        text.Append("source_angles PrimMesher.cs 503\n");
        text.Append("source_path PrimMesher.cs 1240\n");
        text.Append("source_mesh PrimMesher.cs 1453\n");
        text.Append("source_extrude_fn PrimMesher.cs 1703\n");
        text.Append("path circular\n");
        text.Append("winding v1 v2 v3\n");
        text.Append("bottom_cap none\n");
        text.Append("cases 4\n");
        const float medium = (float)LevelOfDetail.Medium;
        const float high = (float)LevelOfDetail.High;
        AppendCircular(text, "torus", CircularTorus(), (byte)ProfileShape.Circle, 100, 150, medium);
        AppendCircular(text, "tube", CircularTube(), (byte)ProfileShape.Square, 100, 150, medium);
        AppendCircular(text, "sphere", CircularSphere(), (byte)ProfileShape.HalfCircle, 100, 100, medium);
        AppendCircular(text, "torus-high", CircularTorus(), (byte)ProfileShape.Circle, 100, 150, high);
        return text.ToString();
    }

    /// <summary>
    /// Circle on Curve1 with the path scale `CreateMesh` stores for a torus.
    /// Hollow stays 0, so the hollow-shape nibble is Same.
    /// </summary>
    static PrimitiveBaseShape CircularTorus()
    {
        PrimitiveBaseShape shape = PrimitiveBaseShape.CreateBox();
        shape.ProfileCurve = (byte)ProfileShape.Circle;
        shape.PathCurve = (byte)Extrusion.Curve1;
        shape.PathScaleX = 100;
        shape.PathScaleY = 150;
        return shape;
    }

    /// <summary>Square on Curve1 with that same torus hole. `CreateCylinder` keeps path scale 100.</summary>
    static PrimitiveBaseShape CircularTube()
    {
        PrimitiveBaseShape shape = PrimitiveBaseShape.CreateCylinder();
        shape.PathScaleX = 100;
        shape.PathScaleY = 150;
        return shape;
    }

    static PrimitiveBaseShape CircularSphere()
    {
        return PrimitiveBaseShape.CreateSphere();
    }

    static void AppendCircular(
        StringBuilder text, string name, PrimitiveBaseShape shape, byte profileCurve, byte scaleX, byte scaleY, float lod)
    {
        if (shape.ProfileCurve != profileCurve)
            throw new InvalidOperationException(name + " profile curve");
        if (shape.PathCurve != (byte)Extrusion.Curve1)
            throw new InvalidOperationException(name + " path curve");
        if (shape.ProfileHollow != 0)
            throw new InvalidOperationException(name + " hollow");
        if (shape.PathScaleX != scaleX || shape.PathScaleY != scaleY)
            throw new InvalidOperationException(name + " path scale");
        if (shape.ProfileBegin != 0 || shape.ProfileEnd != 0 || shape.PathBegin != 0 || shape.PathEnd != 0)
            throw new InvalidOperationException(name + " cut");
        if (shape.PathTaperX != 0 || shape.PathTaperY != 0 || shape.PathTwist != 0 || shape.PathTwistBegin != 0)
            throw new InvalidOperationException(name + " taper or twist");
        if (shape.PathSkew != 0 || shape.PathShearX != 0 || shape.PathShearY != 0 || shape.PathRadiusOffset != 0)
            throw new InvalidOperationException(name + " skew, shear or radius");
        if (shape.PathRevolutions != 0)
            throw new InvalidOperationException(name + " revolutions");

        Vector3 size = new Vector3(2f, 3f, 4f);
        var mesher = new Meshmerizer();
        if (!mesher.TryGetPrimProfileRings(name, shape, size, lod, out PrimProfileRings rings))
            throw new InvalidOperationException(name + " rings failed");
        PrimMesh mesh = ExtrudePinned(mesher, name, shape, lod);
        mesh.Scale(size.X, size.Y, size.Z);
        if (mesh.coords.Count != rings.Vertices.Count)
            throw new InvalidOperationException(name + " vertex count differs");
        for (int i = 0; i < mesh.coords.Count; i++)
        {
            Coord coord = mesh.coords[i];
            Vector3 vertex = rings.Vertices[i];
            if (Bits(coord.X) != Bits(vertex.X) || Bits(coord.Y) != Bits(vertex.Y) || Bits(coord.Z) != Bits(vertex.Z))
                throw new InvalidOperationException(name + " vertex differs");
        }

        text.Append("case ").Append(name).Append('\n');
        Line(text, "profile_begin", shape.ProfileBegin.ToString(CultureInfo.InvariantCulture));
        Line(text, "profile_end", shape.ProfileEnd.ToString(CultureInfo.InvariantCulture));
        Line(text, "path_begin", shape.PathBegin.ToString(CultureInfo.InvariantCulture));
        Line(text, "path_end", shape.PathEnd.ToString(CultureInfo.InvariantCulture));
        Line(text, "profile_curve", shape.ProfileCurve.ToString(CultureInfo.InvariantCulture));
        Line(text, "path_curve", shape.PathCurve.ToString(CultureInfo.InvariantCulture));
        Line(text, "path_scale_x", shape.PathScaleX.ToString(CultureInfo.InvariantCulture));
        Line(text, "path_scale_y", shape.PathScaleY.ToString(CultureInfo.InvariantCulture));
        Line(text, "hollow", shape.ProfileHollow.ToString(CultureInfo.InvariantCulture));
        text.Append("size ").Append(Hex(size.X)).Append(' ').Append(Hex(size.Y)).Append(' ').Append(Hex(size.Z)).Append('\n');
        text.Append("lod ").Append(((int)lod).ToString(CultureInfo.InvariantCulture)).Append('\n');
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
    }

    internal static string CaptureHollow()
    {
        string first = ReadHollow();
        string second = ReadHollow();
        if (first != second)
            throw new InvalidOperationException("hollow extrusions differed between two reads");
        return first;
    }

    static string ReadHollow()
    {
        var text = new StringBuilder();
        text.Append("format 1\n");
        text.Append("method TryGetPrimProfileRings\n");
        text.Append("source Meshmerizer.cs 786-814\n");
        text.Append("source_extrude Meshmerizer.cs 821-947\n");
        text.Append("source_profile PrimMesher.cs 608\n");
        text.Append("source_hollow PrimMesher.cs 675-918\n");
        text.Append("source_angles PrimMesher.cs 503\n");
        text.Append("source_path PrimMesher.cs 1240\n");
        text.Append("source_mesh PrimMesher.cs 1453\n");
        text.Append("source_extrude_fn PrimMesher.cs 1703\n");
        text.Append("source_measure PrimMesher.cs 1618-1656\n");
        text.Append("path mixed\n");
        text.Append("winding v1 v2 v3\n");
        text.Append("bottom_cap per-case\n");
        text.Append("cases 5\n");
        AppendHollow(text, "box-hollow", HollowBox(), false, 100, 100);
        AppendHollow(text, "box-cut-hollow", HollowCutBox(), false, 100, 100);
        AppendHollow(text, "circle-square-hollow", HollowCircleSquare(), false, 100, 100);
        AppendHollow(text, "square-circle-hollow", HollowSquareCircle(), false, 100, 100);
        AppendHollow(text, "torus-hollow", HollowTorus(), true, 100, 150);
        return text.ToString();
    }

    /// <summary>27500 * 2e-5 is 0.55, under both hollow clamps.</summary>
    const ushort HollowAmount = 27500;

    static PrimitiveBaseShape HollowBox()
    {
        PrimitiveBaseShape shape = PrimitiveBaseShape.CreateBox();
        shape.ProfileHollow = HollowAmount;
        return shape;
    }

    /// <summary>The cut box's ProfileBegin, plus the same hollow.</summary>
    static PrimitiveBaseShape HollowCutBox()
    {
        PrimitiveBaseShape shape = PrimitiveBaseShape.CreateBox();
        shape.ProfileBegin = 9375;
        shape.ProfileHollow = HollowAmount;
        return shape;
    }

    /// <summary>A circle with a square hole. The stitch counts differ.</summary>
    static PrimitiveBaseShape HollowCircleSquare()
    {
        PrimitiveBaseShape shape = PrimitiveBaseShape.CreateBox();
        shape.ProfileShape = ProfileShape.Circle;
        shape.HollowShape = HollowShape.Square;
        shape.ProfileHollow = HollowAmount;
        return shape;
    }

    /// <summary>A square with a circular hole. The inner ring has more vertices.</summary>
    static PrimitiveBaseShape HollowSquareCircle()
    {
        PrimitiveBaseShape shape = PrimitiveBaseShape.CreateBox();
        shape.ProfileShape = ProfileShape.Square;
        shape.HollowShape = HollowShape.Circle;
        shape.ProfileHollow = HollowAmount;
        return shape;
    }

    /// <summary>The torus hole from the circular row, with the same hollow.</summary>
    static PrimitiveBaseShape HollowTorus()
    {
        PrimitiveBaseShape shape = PrimitiveBaseShape.CreateBox();
        shape.ProfileShape = ProfileShape.Circle;
        shape.PathCurve = (byte)Extrusion.Curve1;
        shape.PathScaleX = 100;
        shape.PathScaleY = 150;
        shape.ProfileHollow = HollowAmount;
        return shape;
    }

    static void AppendHollow(
        StringBuilder text, string name, PrimitiveBaseShape shape, bool circular, byte scaleX, byte scaleY)
    {
        if (shape.ProfileHollow != HollowAmount)
            throw new InvalidOperationException(name + " hollow");
        if (circular)
        {
            if (shape.PathCurve != (byte)Extrusion.Curve1)
                throw new InvalidOperationException(name + " path curve");
            if (shape.ProfileBegin != 0 || shape.ProfileEnd != 0 || shape.PathBegin != 0 || shape.PathEnd != 0)
                throw new InvalidOperationException(name + " cut");
        }
        else if (shape.PathCurve != (byte)Extrusion.Straight)
            throw new InvalidOperationException(name + " path curve");
        if (shape.PathScaleX != scaleX || shape.PathScaleY != scaleY)
            throw new InvalidOperationException(name + " path scale");
        if (shape.PathTaperX != 0 || shape.PathTaperY != 0 || shape.PathTwist != 0 || shape.PathTwistBegin != 0)
            throw new InvalidOperationException(name + " taper or twist");
        if (shape.PathSkew != 0 || shape.PathShearX != 0 || shape.PathShearY != 0 || shape.PathRadiusOffset != 0)
            throw new InvalidOperationException(name + " skew, shear or radius");
        if (shape.PathRevolutions != 0)
            throw new InvalidOperationException(name + " revolutions");

        Vector3 size = new Vector3(2f, 3f, 4f);
        const float lod = (float)LevelOfDetail.Medium;
        var mesher = new Meshmerizer();
        if (!mesher.TryGetPrimProfileRings(name, shape, size, lod, out PrimProfileRings rings))
            throw new InvalidOperationException(name + " rings failed");
        PrimMesh mesh = ExtrudePinned(mesher, name, shape, lod);
        mesh.Scale(size.X, size.Y, size.Z);
        if (mesh.coords.Count != rings.Vertices.Count)
            throw new InvalidOperationException(name + " vertex count differs");
        for (int i = 0; i < mesh.coords.Count; i++)
        {
            Coord coord = mesh.coords[i];
            Vector3 vertex = rings.Vertices[i];
            if (Bits(coord.X) != Bits(vertex.X) || Bits(coord.Y) != Bits(vertex.Y) || Bits(coord.Z) != Bits(vertex.Z))
                throw new InvalidOperationException(name + " vertex differs");
        }

        text.Append("case ").Append(name).Append('\n');
        Line(text, "profile_begin", shape.ProfileBegin.ToString(CultureInfo.InvariantCulture));
        Line(text, "profile_end", shape.ProfileEnd.ToString(CultureInfo.InvariantCulture));
        Line(text, "path_begin", shape.PathBegin.ToString(CultureInfo.InvariantCulture));
        Line(text, "path_end", shape.PathEnd.ToString(CultureInfo.InvariantCulture));
        Line(text, "profile_curve", shape.ProfileCurve.ToString(CultureInfo.InvariantCulture));
        Line(text, "path_curve", shape.PathCurve.ToString(CultureInfo.InvariantCulture));
        Line(text, "path_scale_x", shape.PathScaleX.ToString(CultureInfo.InvariantCulture));
        Line(text, "path_scale_y", shape.PathScaleY.ToString(CultureInfo.InvariantCulture));
        Line(text, "hollow", shape.ProfileHollow.ToString(CultureInfo.InvariantCulture));
        text.Append("bottom_cap ").Append(circular ? "none" : "flip v1 with v3").Append('\n');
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
    }

    internal static string CaptureSweep()
    {
        string first = ReadSweep();
        string second = ReadSweep();
        if (first != second)
            throw new InvalidOperationException("parameter sweep differed between two reads");
        return first;
    }

    static string ReadSweep()
    {
        var text = new StringBuilder();
        text.Append("format 1\n");
        text.Append("method TryGetPrimProfileRings\n");
        text.Append("source Meshmerizer.cs 786-814\n");
        text.Append("source_extrude Meshmerizer.cs 821-947\n");
        text.Append("source_profile PrimMesher.cs 608\n");
        text.Append("source_angles PrimMesher.cs 503\n");
        text.Append("source_path PrimMesher.cs 1240\n");
        text.Append("source_create PrimMesher.cs 1263\n");
        text.Append("source_mesh PrimMesher.cs 1453\n");
        text.Append("source_extrude_fn PrimMesher.cs 1703\n");
        text.Append("path mixed\n");
        text.Append("winding v1 v2 v3\n");
        text.Append("bottom_cap per-case\n");
        text.Append("cases 10\n");
        AppendSweep(text, "taper-box", SweepTaperBox());
        AppendSweep(text, "twist-box", SweepTwistBox());
        AppendSweep(text, "shear-box", SweepShearBox());
        AppendSweep(text, "path-cut-box", SweepPathCutBox());
        AppendSweep(text, "skew-torus", SweepSkewTorus());
        AppendSweep(text, "radius-torus", SweepRadiusTorus());
        AppendSweep(text, "turn-torus", SweepTurnTorus());
        AppendSweep(text, "twist-torus", SweepTwistTorus());
        AppendSweep(text, "shear-torus", SweepShearTorus());
        AppendSweep(text, "taper-skew-torus", SweepTaperSkewTorus());
        return text.ToString();
    }

    static PrimitiveBaseShape SweepTaperBox()
    {
        PrimitiveBaseShape shape = PrimitiveBaseShape.CreateBox();
        shape.PathScaleX = 50;
        shape.PathScaleY = 150;
        return shape;
    }

    static PrimitiveBaseShape SweepTwistBox()
    {
        PrimitiveBaseShape shape = PrimitiveBaseShape.CreateBox();
        shape.PathTwist = 100;
        return shape;
    }

    static PrimitiveBaseShape SweepShearBox()
    {
        PrimitiveBaseShape shape = PrimitiveBaseShape.CreateBox();
        shape.PathShearX = 40;
        shape.PathShearY = 216;
        return shape;
    }

    static PrimitiveBaseShape SweepPathCutBox()
    {
        PrimitiveBaseShape shape = PrimitiveBaseShape.CreateBox();
        shape.PathBegin = 12500;
        shape.PathEnd = 12500;
        return shape;
    }

    static PrimitiveBaseShape SweepSkewTorus()
    {
        PrimitiveBaseShape shape = CircularTorus();
        shape.PathSkew = 40;
        return shape;
    }

    /// <summary>
    /// The skewed torus with both circular tapers at the sbyte boundary.
    /// <c>Path.Create</c> clamps ±1 to ±0.999 before the circular arm.
    /// </summary>
    static PrimitiveBaseShape SweepTaperSkewTorus()
    {
        PrimitiveBaseShape shape = SweepSkewTorus();
        shape.PathTaperX = 100;
        shape.PathTaperY = -100;
        return shape;
    }

    static PrimitiveBaseShape SweepRadiusTorus()
    {
        PrimitiveBaseShape shape = CircularTorus();
        shape.PathRadiusOffset = 40;
        return shape;
    }

    static PrimitiveBaseShape SweepTurnTorus()
    {
        PrimitiveBaseShape shape = CircularTorus();
        shape.PathRevolutions = 66;
        return shape;
    }

    static PrimitiveBaseShape SweepTwistTorus()
    {
        PrimitiveBaseShape shape = CircularTorus();
        shape.PathTwist = 50;
        return shape;
    }

    static PrimitiveBaseShape SweepShearTorus()
    {
        PrimitiveBaseShape shape = CircularTorus();
        shape.PathShearY = 40;
        return shape;
    }

    static void AppendSweep(StringBuilder text, string name, PrimitiveBaseShape shape)
    {
        RequireSweep(name, shape);
        Vector3 size = new Vector3(2f, 3f, 4f);
        const float lod = (float)LevelOfDetail.Medium;
        var mesher = new Meshmerizer();
        if (!mesher.TryGetPrimProfileRings(name, shape, size, lod, out PrimProfileRings rings))
            throw new InvalidOperationException(name + " rings failed");
        PrimMesh mesh = ExtrudePinned(mesher, name, shape, lod);
        mesh.Scale(size.X, size.Y, size.Z);
        if (mesh.coords.Count != rings.Vertices.Count)
            throw new InvalidOperationException(name + " vertex count differs");
        for (int i = 0; i < mesh.coords.Count; i++)
        {
            Coord coord = mesh.coords[i];
            Vector3 vertex = rings.Vertices[i];
            if (Bits(coord.X) != Bits(vertex.X) || Bits(coord.Y) != Bits(vertex.Y) || Bits(coord.Z) != Bits(vertex.Z))
                throw new InvalidOperationException(name + " vertex differs");
        }

        text.Append("case ").Append(name).Append('\n');
        Line(text, "profile_begin", shape.ProfileBegin.ToString(CultureInfo.InvariantCulture));
        Line(text, "profile_end", shape.ProfileEnd.ToString(CultureInfo.InvariantCulture));
        Line(text, "path_begin", shape.PathBegin.ToString(CultureInfo.InvariantCulture));
        Line(text, "path_end", shape.PathEnd.ToString(CultureInfo.InvariantCulture));
        Line(text, "profile_curve", shape.ProfileCurve.ToString(CultureInfo.InvariantCulture));
        Line(text, "path_curve", shape.PathCurve.ToString(CultureInfo.InvariantCulture));
        Line(text, "path_scale_x", shape.PathScaleX.ToString(CultureInfo.InvariantCulture));
        Line(text, "path_scale_y", shape.PathScaleY.ToString(CultureInfo.InvariantCulture));
        Line(text, "path_shear_x", shape.PathShearX.ToString(CultureInfo.InvariantCulture));
        Line(text, "path_shear_y", shape.PathShearY.ToString(CultureInfo.InvariantCulture));
        Line(text, "path_twist", shape.PathTwist.ToString(CultureInfo.InvariantCulture));
        Line(text, "path_twist_begin", shape.PathTwistBegin.ToString(CultureInfo.InvariantCulture));
        Line(text, "path_taper_x", shape.PathTaperX.ToString(CultureInfo.InvariantCulture));
        Line(text, "path_taper_y", shape.PathTaperY.ToString(CultureInfo.InvariantCulture));
        Line(text, "path_skew", shape.PathSkew.ToString(CultureInfo.InvariantCulture));
        Line(text, "path_radius_offset", shape.PathRadiusOffset.ToString(CultureInfo.InvariantCulture));
        Line(text, "path_revolutions", shape.PathRevolutions.ToString(CultureInfo.InvariantCulture));
        Line(text, "hollow", shape.ProfileHollow.ToString(CultureInfo.InvariantCulture));
        text.Append("bottom_cap ").Append(SweepBottomCap(shape)).Append('\n');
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
    }

    /// <summary>
    /// The straight arm always flips the first layer. A circular path flips
    /// for a path cut, taper, skew, twist or radius offset. Shear and
    /// revolutions do not.
    /// </summary>
    static string SweepBottomCap(PrimitiveBaseShape shape)
    {
        if (shape.PathCurve == (byte)Extrusion.Straight || shape.PathCurve == (byte)Extrusion.Flexible)
            return "flip v1 with v3";
        int twistBegin = shape.PathTwistBegin * 36 / 10;
        int twistEnd = shape.PathTwist * 36 / 10;
        bool flip = shape.PathBegin != 0 || shape.PathEnd != 0
            || shape.PathTaperX != 0 || shape.PathTaperY != 0
            || shape.PathSkew != 0
            || twistEnd != twistBegin
            || shape.PathRadiusOffset != 0;
        return flip ? "flip v1 with v3" : "none";
    }

    static void RequireSweep(string name, PrimitiveBaseShape shape)
    {
        if (shape.ProfileHollow != 0)
            throw new InvalidOperationException(name + " hollow");
        if (shape.ProfileBegin != 0 || shape.ProfileEnd != 0)
            throw new InvalidOperationException(name + " profile cut");
        switch (name)
        {
            case "taper-box":
                RequireStraightBox(name, shape);
                if (shape.PathScaleX != 50 || shape.PathScaleY != 150)
                    throw new InvalidOperationException(name + " path scale");
                RequireTwistShearSkew(name, shape, true);
                break;
            case "twist-box":
                RequireStraightBox(name, shape);
                if (shape.PathTwist != 100 || shape.PathTwistBegin != 0)
                    throw new InvalidOperationException(name + " twist");
                if (shape.PathScaleX != 100 || shape.PathScaleY != 100)
                    throw new InvalidOperationException(name + " path scale");
                if (shape.PathShearX != 0 || shape.PathShearY != 0 || shape.PathBegin != 0 || shape.PathEnd != 0)
                    throw new InvalidOperationException(name + " shear or cut");
                break;
            case "shear-box":
                RequireStraightBox(name, shape);
                if (shape.PathShearX != 40 || shape.PathShearY != 216)
                    throw new InvalidOperationException(name + " shear");
                if (shape.PathScaleX != 100 || shape.PathScaleY != 100 || shape.PathTwist != 0)
                    throw new InvalidOperationException(name + " scale or twist");
                break;
            case "path-cut-box":
                RequireStraightBox(name, shape);
                if (shape.PathBegin != 12500 || shape.PathEnd != 12500)
                    throw new InvalidOperationException(name + " path cut");
                if (shape.PathScaleX != 100 || shape.PathScaleY != 100 || shape.PathTwist != 0)
                    throw new InvalidOperationException(name + " scale or twist");
                if (shape.PathShearX != 0 || shape.PathShearY != 0)
                    throw new InvalidOperationException(name + " shear");
                break;
            case "skew-torus":
                RequireTorus(name, shape);
                if (shape.PathSkew != 40)
                    throw new InvalidOperationException(name + " skew");
                if (shape.PathTwist != 0 || shape.PathRadiusOffset != 0 || shape.PathRevolutions != 0 || shape.PathShearY != 0)
                    throw new InvalidOperationException(name + " other path field");
                break;
            case "taper-skew-torus":
                RequireTorusShape(name, shape);
                if (shape.PathTaperX != 100 || shape.PathTaperY != -100)
                    throw new InvalidOperationException(name + " taper");
                if (shape.PathSkew != 40)
                    throw new InvalidOperationException(name + " skew");
                if (shape.PathTwist != 0 || shape.PathRadiusOffset != 0 || shape.PathRevolutions != 0 || shape.PathShearY != 0)
                    throw new InvalidOperationException(name + " other path field");
                break;
            case "radius-torus":
                RequireTorus(name, shape);
                if (shape.PathRadiusOffset != 40)
                    throw new InvalidOperationException(name + " radius");
                if (shape.PathSkew != 0 || shape.PathTwist != 0 || shape.PathRevolutions != 0)
                    throw new InvalidOperationException(name + " other path field");
                break;
            case "turn-torus":
                RequireTorus(name, shape);
                if (shape.PathRevolutions != 66)
                    throw new InvalidOperationException(name + " revolutions");
                if (shape.PathSkew != 0 || shape.PathTwist != 0 || shape.PathRadiusOffset != 0 || shape.PathShearY != 0)
                    throw new InvalidOperationException(name + " other path field");
                break;
            case "twist-torus":
                RequireTorus(name, shape);
                if (shape.PathTwist != 50 || shape.PathTwistBegin != 0)
                    throw new InvalidOperationException(name + " twist");
                if (shape.PathSkew != 0 || shape.PathRadiusOffset != 0 || shape.PathRevolutions != 0)
                    throw new InvalidOperationException(name + " other path field");
                break;
            case "shear-torus":
                RequireTorus(name, shape);
                if (shape.PathShearY != 40 || shape.PathShearX != 0)
                    throw new InvalidOperationException(name + " shear");
                if (shape.PathSkew != 0 || shape.PathTwist != 0 || shape.PathRevolutions != 0 || shape.PathRadiusOffset != 0)
                    throw new InvalidOperationException(name + " other path field");
                break;
            default:
                throw new InvalidOperationException(name + " is not a sweep case");
        }
    }

    static void RequireStraightBox(string name, PrimitiveBaseShape shape)
    {
        if (shape.PathCurve != (byte)Extrusion.Straight || shape.ProfileCurve != (byte)ProfileShape.Square)
            throw new InvalidOperationException(name + " profile");
        if (shape.PathTaperX != 0 || shape.PathTaperY != 0 || shape.PathSkew != 0 || shape.PathRadiusOffset != 0)
            throw new InvalidOperationException(name + " circular field");
        if (shape.PathRevolutions != 0)
            throw new InvalidOperationException(name + " revolutions");
    }

    static void RequireTorus(string name, PrimitiveBaseShape shape)
    {
        RequireTorusShape(name, shape);
        if (shape.PathTaperX != 0 || shape.PathTaperY != 0)
            throw new InvalidOperationException(name + " taper");
    }

    static void RequireTorusShape(string name, PrimitiveBaseShape shape)
    {
        if (shape.PathCurve != (byte)Extrusion.Curve1 || shape.ProfileCurve != (byte)ProfileShape.Circle)
            throw new InvalidOperationException(name + " profile");
        if (shape.PathScaleX != 100 || shape.PathScaleY != 150)
            throw new InvalidOperationException(name + " path scale");
        if (shape.PathBegin != 0 || shape.PathEnd != 0)
            throw new InvalidOperationException(name + " path cut");
    }

    static void RequireTwistShearSkew(string name, PrimitiveBaseShape shape, bool scalesDiffer)
    {
        if (!scalesDiffer && (shape.PathScaleX != 100 || shape.PathScaleY != 100))
            throw new InvalidOperationException(name + " path scale");
        if (shape.PathShearX != 0 || shape.PathShearY != 0 || shape.PathTwist != 0 || shape.PathTwistBegin != 0)
            throw new InvalidOperationException(name + " shear or twist");
        if (shape.PathBegin != 0 || shape.PathEnd != 0 || shape.PathSkew != 0)
            throw new InvalidOperationException(name + " cut or skew");
    }

    /// <summary>
    /// Calls private ExtrudePrimShape and reads the out PrimMesh.
    /// </summary>
    static PrimMesh ExtrudePinned(Meshmerizer mesher, string name, PrimitiveBaseShape shape, float lod)
    {
        MethodInfo method = typeof(Meshmerizer).GetMethod(
            "ExtrudePrimShape",
            BindingFlags.Instance | BindingFlags.NonPublic)
            ?? throw new InvalidOperationException("ExtrudePrimShape was not found");
        object[] args = { name, shape, lod, null };
        object result;
        try
        {
            result = method.Invoke(mesher, args)
                ?? throw new InvalidOperationException("ExtrudePrimShape returned null");
        }
        catch (TargetInvocationException exception)
        {
            throw exception.InnerException ?? exception;
        }
        if (result is not bool extruded || !extruded)
            throw new InvalidOperationException("ExtrudePrimShape failed");
        if (args[3] is not PrimMesh mesh)
            throw new InvalidOperationException("ExtrudePrimShape did not return a mesh");
        return mesh;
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
