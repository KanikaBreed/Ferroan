// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// Hull and mesh cooks on the deterministic linux-x64 joltc the pin records:
// JoltPhysicsBackend.CreateConvexHullShape (1743-1756), CreateMeshShape
// (1758-1790), CreateCompoundShape (1792-1834), CreateHullCompoundShape
// (1836-1864) and GetShapeVolume (2693-2701), with the registry state of
// the linkset compound and every compound's native sub-shape readback: the
// child transforms and user data the cooked compound itself holds, read
// through joltc's JPH_CompoundShape_GetNumSubShapes and
// JPH_CompoundShape_GetSubShape, which the managed shape record does not
// copy. The cell cases are the box, the cut box and the hollow box at the
// size and LOD the cells fixture uses (Meshmerizer TryGetPrimProfileRings,
// Meshmerizer.cs 786-814), cooked the way PrimHullCells.Cook (415-438) and
// CookCompound (445-473) cook their build candidates: every cell on its own
// as one hull, then the cells as one compound. Each cell case also records
// the real Build acceptance (PrimHullCells.cs 123-171) over the same rings:
// the whole mesher mesh CookMeshShapeCore's cellsWanted reads (JoltScene.cs
// 1625-1640), its MeshVolume (683-696) and its AssessMesh (508-540), then
// Build itself through the backend — the winning sector and span in degrees,
// the pieces and spans, the cells and their digest, the volume bits, the
// pairs cooked and the coarsened flag (PrimHullCellSet 40-70). Two more
// cases are Build-only, the cells fixture's competing shapes: the circle
// with a square hole, whose fine pair wins at once, and the torus, whose
// 144-cell fine split is past MaxCells, so six coarse candidates compete
// on volume and every pair is counted. All five of those cases mesh at
// the 2 x 3 x 4 size and LOD the cells fixture records; the mesh case,
// which the mesher does not touch, is one unit cube.
// The linkset compound is two tetrahedron hulls, the root at the origin
// with child user data 1001 and the child two metres away with 1002, the
// shape a linkset's compound holds (JoltPrim.cs 2127); a rotated variant
// turns the child a quarter turn about Z, the non-identity orientation the
// identity-orientation case cannot show the native compound stores. It
// writes fixtures/jolt-record/hull-cells.txt.
// The pinned checkout is not modified.

using System.Collections;
using System.Globalization;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Text;
using OpenSim.Framework;
using OpenSim.Region.PhysicsModules.Jolt;
using OpenSim.Region.PhysicsModules.Jolt.Backend;
using OpenSim.Region.PhysicsModules.Meshing;
using OpenSim.Region.PhysicsModules.SharedBase;

namespace Ferroan.JoltConfigOracle;

static partial class RecordOracle
{
    static string HullCellsText()
    {
        string first = CaptureHullCells();
        string second = CaptureHullCells();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("hull cell cooking differed between two reads");
        return first;
    }

    static string CaptureHullCells()
    {
        var text = new StringBuilder();
        var backend = new JoltPhysicsBackend();
        try
        {
            backend.Initialize(PhysicsBackendSettings.Default);
            bool twoSided = (bool)Member(Member(backend, "_settings"), "TwoSidedMeshes");
            text.Append(FormatLine).Append('\n');
            text.Append("method hull JoltPhysicsBackend.cs 1743-1756\n");
            text.Append("method mesh JoltPhysicsBackend.cs 1758-1790\n");
            text.Append("method linkset-compound JoltPhysicsBackend.cs 1792-1834\n");
            text.Append("method hull-compound JoltPhysicsBackend.cs 1836-1864\n");
            text.Append("method volume JoltPhysicsBackend.cs 2693-2701\n");
            text.Append("source PrimHullCells.cs 393-413 445-473\n");
            text.Append("source build PrimHullCells.cs 123-179 416-438\n");
            text.Append("source assess PrimHullCells.cs 483-540 680-696\n");
            text.Append("source whole JoltScene.cs 1625-1640\n");
            text.Append("source rings Meshmerizer.cs 786-814\n");
            text.Append("byte_order little-endian\n");
            text.Append("two_sided ").Append(twoSided ? "1" : "0").Append('\n');
            text.Append("cases 8\n");
            AppendHullCellCase(text, backend, "box", PrimitiveBaseShape.CreateBox());
            PrimitiveBaseShape cut = PrimitiveBaseShape.CreateBox();
            cut.ProfileBegin = 9375;
            AppendHullCellCase(text, backend, "cut-box", cut);
            PrimitiveBaseShape hollow = PrimitiveBaseShape.CreateBox();
            hollow.ProfileHollow = 27500;
            AppendHullCellCase(text, backend, "box-hollow", hollow);
            AppendBuildCase(text, backend, "circle-square-hollow", CircleSquareHollow());
            AppendBuildCase(text, backend, "torus-hollow", HollowTorus());
            AppendMeshCase(text, backend);
            AppendLinksetCompoundCase(text, backend);
            AppendLinksetCompoundRotatedCase(text, backend);
        }
        finally
        {
            backend.Dispose();
        }
        return text.ToString();
    }

    // One cell case: the fine candidate and its coarser siblings, the digest
    // over every build candidate's cells as the cells fixture records it,
    // then the cook. Each cell is cooked on its own first, measured and
    // released; then the cells go through PrimHullCells.CookCompound, the
    // production path, which releases the hulls into the compound and the
    // caller releases the compound (445-473, 415-438).
    static void AppendHullCellCase(
        StringBuilder text,
        JoltPhysicsBackend backend,
        string name,
        PrimitiveBaseShape shape)
    {
        // The mesher takes the size as an OpenMetaverse vector, the way
        // RingsOracle's cell capture passes it.
        OpenMetaverse.Vector3 size = new(2f, 3f, 4f);
        const float lod = (float)LevelOfDetail.Medium;
        var mesher = new Meshmerizer();
        if (!mesher.TryGetPrimProfileRings(name, shape, size, lod, out PrimProfileRings rings))
            throw new InvalidOperationException(name + " rings failed");
        HullCellApi api = NewHullCellApi();
        List<object> build = HullCellBuild(api, rings);
        var groups = new List<List<System.Numerics.Vector3>>[build.Count];
        for (int i = 0; i < build.Count; i++)
            groups[i] = ReadCellPoints(api, rings, build[i]);
        List<System.Numerics.Vector3[]> cells = groups[0].ConvertAll(cell => cell.ToArray());
        if (cells.Count == 0)
            throw new InvalidOperationException(name + " has no cells");

        text.Append("case ").Append(name).Append('\n');
        AppendCellParams(text, shape, size, lod);
        Line(text, "cells", cells.Count.ToString(CultureInfo.InvariantCulture));
        text.Append("cells_digest ").Append(CellsDigest(groups)).Append('\n');

        for (int i = 0; i < cells.Count; i++)
        {
            ShapeId hull = backend.CreateConvexHullShape(cells[i]);
            if (!hull.IsValid)
                throw new InvalidOperationException(name + " cell " + i + " did not cook");
            Line(text, "hull " + i + " points", cells[i].Length.ToString(CultureInfo.InvariantCulture));
            Line(text, "hull " + i + " volume", F(backend.GetShapeVolume(hull)));
            backend.ReleaseShape(hull);
        }
        ShapeId compound = CookCompoundVia(backend, cells.ToArray(), out int failed);
        if (failed != 0 || !compound.IsValid)
            throw new InvalidOperationException(name + " compound cook failed: " + failed);
        Line(text, "compound_volume", F(backend.GetShapeVolume(compound)));
        // CookCompound returns a lone hull for one cell and the hull compound
        // otherwise; only the compound has native sub-shapes to read back.
        if (cells.Count > 1)
            AppendNativeSubShapes(text, backend, compound);
        Line(text, "failed", failed.ToString(CultureInfo.InvariantCulture));
        backend.ReleaseShape(compound);
        AppendBuildAcceptance(text, backend, api, mesher, shape, size, lod, rings);
    }

    // The real Build acceptance (PrimHullCells.cs 123-171) over the same
    // rings the cook section above cooked: the whole mesher mesh
    // CookMeshShapeCore's cellsWanted reads (JoltScene.cs 1625-1640), the
    // mesh volume the candidates are measured against (MeshVolume
    // 683-696) and the assessment the mass rule reads (AssessMesh 508-540),
    // then Build itself through the backend. Build cooks and releases every
    // candidate it tries (Cook 416-438), so the backend's table is as the
    // cook section left it when this returns. Everything below is recorded
    // from Build's own set: the winning sector and span in degrees, the
    // pieces and spans, the winning cells and their digest, the volume bits,
    // the pairs cooked and the coarsened flag.
    static void AppendBuildAcceptance(
        StringBuilder text,
        JoltPhysicsBackend backend,
        HullCellApi api,
        Meshmerizer mesher,
        PrimitiveBaseShape shape,
        OpenMetaverse.Vector3 size,
        float lod,
        PrimProfileRings rings)
    {
        IMesh whole = mesher.CreateMesh("jolt-prim", shape, size, lod, true, false, false);
        if (whole == null)
            throw new InvalidOperationException("the whole mesh was null");
        float[] vertices = whole.getVertexListAsFloat();
        int[] indices = whole.getIndexListAsInt();
        if (vertices == null || indices == null || vertices.Length < 12 || indices.Length < 3)
            throw new InvalidOperationException("the whole mesh geometry is unusable");
        double meshVolume = (double)CellCall(api.MeshVolume, vertices, indices);
        object assessment = CellCall(api.Assess, vertices, indices);
        // Reason is null when the mesh is trusted, so it is read as a field
        // rather than through Member, which refuses nulls.
        FieldInfo reason = assessment.GetType().GetField("Reason", Inst)
            ?? throw new InvalidOperationException("MeshAssessment has no Reason");
        string reasonText = (string)reason.GetValue(assessment)! ?? "-";
        Line(text, "build mesh_volume", D(meshVolume));
        text.Append("build assess trusted ").Append(reasonText == "-" ? "1" : "0")
            .Append(" reason ").Append(reasonText).Append('\n');
        Line(text, "build rim", Member(assessment, "RimEdges") + " " + D((double)Member(assessment, "RimOffPlane")));
        Line(text, "build signed_volume", D((double)Member(assessment, "SignedVolume")));

        object set = CellCall(api.Build, backend, rings, meshVolume);
        bool success = (bool)Member(set, "Success");
        string failure = (string)Member(set, "Failure");
        text.Append("build success ").Append(success ? "1" : "0").Append(" failure ")
            .Append(string.IsNullOrEmpty(failure) ? "-" : failure).Append('\n');
        Line(text, "build pairs_cooked",
            ((int)Member(set, "PairsCooked")).ToString(CultureInfo.InvariantCulture));
        text.Append("build coarsened ").Append((bool)Member(set, "Coarsened") ? "1" : "0").Append('\n');
        if (!success)
            return;
        System.Numerics.Vector3[][] cells = (System.Numerics.Vector3[][])Member(set, "Cells");
        text.Append("build winner sector ").Append(D((double)Member(set, "SectorDegrees")))
            .Append(" span ").Append(D((double)Member(set, "SpanDegrees")))
            .Append(" pieces ").Append(((int)Member(set, "Pieces")).ToString(CultureInfo.InvariantCulture))
            .Append(" spans ").Append(((int)Member(set, "Spans")).ToString(CultureInfo.InvariantCulture))
            .Append(" cells ").Append(cells.Length.ToString(CultureInfo.InvariantCulture)).Append('\n');
        var winner = new List<List<System.Numerics.Vector3>>[1];
        winner[0] = cells.Select(row => row.ToList()).ToList();
        Line(text, "build cells_digest", CellsDigest(winner));
        text.Append("build cells_volume ").Append(D((double)Member(set, "CellsVolume")))
            .Append(" mesh_volume ").Append(D((double)Member(set, "MeshVolume")))
            .Append(" volume_ratio ").Append(D((double)Member(set, "VolumeRatio"))).Append('\n');
    }

    // A Build-only acceptance case: the parameters and the Build lines, no
    // per-cell cook. These two are the candidates fixture's competing
    // shapes. The circle with a square hole fits at its fine split, so the
    // fine pair wins at once and one pair is cooked: an implementation
    // without the fine-first rule (Build 152-156) would cook every
    // candidate and count more pairs. The torus's fine split is 144 cells,
    // past MaxCells, so Build coarsens and the six coarse candidates
    // compete on volume (145-166): the pairs counted, the coarsened flag
    // and the winner are only what this acceptance decides.
    static void AppendBuildCase(
        StringBuilder text,
        JoltPhysicsBackend backend,
        string name,
        PrimitiveBaseShape shape)
    {
        OpenMetaverse.Vector3 size = new(2f, 3f, 4f);
        const float lod = (float)LevelOfDetail.Medium;
        var mesher = new Meshmerizer();
        if (!mesher.TryGetPrimProfileRings(name, shape, size, lod, out PrimProfileRings rings))
            throw new InvalidOperationException(name + " rings failed");
        HullCellApi api = NewHullCellApi();
        text.Append("case ").Append(name).Append('\n');
        AppendCellParams(text, shape, size, lod);
        AppendBuildAcceptance(text, backend, api, mesher, shape, size, lod, rings);
    }

    // The two builders the cells fixture names, as RingsOracle records
    // them: a circle with a square hole on a straight path, and the torus —
    // the circle on Curve1 with the path scales CreateMesh stores for a
    // torus — both at the 27500 hollow (0.55 of a side, under both hollow
    // clamps). The ProfileCurve the mesher reads carries the hollow shape
    // in its high nibble, so these are set through the properties, not the
    // raw byte.
    static PrimitiveBaseShape CircleSquareHollow()
    {
        PrimitiveBaseShape shape = PrimitiveBaseShape.CreateBox();
        shape.ProfileShape = ProfileShape.Circle;
        shape.HollowShape = HollowShape.Square;
        shape.ProfileHollow = 27500;
        return shape;
    }

    static PrimitiveBaseShape HollowTorus()
    {
        PrimitiveBaseShape shape = PrimitiveBaseShape.CreateBox();
        shape.ProfileShape = ProfileShape.Circle;
        shape.PathCurve = (byte)Extrusion.Curve1;
        shape.PathScaleX = 100;
        shape.PathScaleY = 150;
        shape.ProfileHollow = 27500;
        return shape;
    }

    static void AppendCellParams(
        StringBuilder text,
        PrimitiveBaseShape shape,
        OpenMetaverse.Vector3 size,
        float lod)
    {
        Line(text, "profile_curve", shape.ProfileCurve.ToString(CultureInfo.InvariantCulture));
        Line(text, "profile_begin", shape.ProfileBegin.ToString(CultureInfo.InvariantCulture));
        Line(text, "profile_end", shape.ProfileEnd.ToString(CultureInfo.InvariantCulture));
        Line(text, "path_begin", shape.PathBegin.ToString(CultureInfo.InvariantCulture));
        Line(text, "path_end", shape.PathEnd.ToString(CultureInfo.InvariantCulture));
        Line(text, "path_curve", shape.PathCurve.ToString(CultureInfo.InvariantCulture));
        Line(text, "path_scale_x", shape.PathScaleX.ToString(CultureInfo.InvariantCulture));
        Line(text, "path_scale_y", shape.PathScaleY.ToString(CultureInfo.InvariantCulture));
        Line(text, "hollow", shape.ProfileHollow.ToString(CultureInfo.InvariantCulture));
        text.Append("size ")
            .Append(F(size.X)).Append(' ').Append(F(size.Y)).Append(' ').Append(F(size.Z))
            .Append('\n');
        Line(text, "lod", ((int)lod).ToString(CultureInfo.InvariantCulture));
    }

    // One unit cube, closed and consistently wound, cooked one-sided unless
    // the backend says otherwise. A mesh shape reports volume 0
    // (JoltPhysicsBackend.cs 1762-1763); the record shows the cook answered.
    static void AppendMeshCase(StringBuilder text, JoltPhysicsBackend backend)
    {
        System.Numerics.Vector3[] vertices =
        {
            new(0f, 0f, 0f), new(1f, 0f, 0f), new(1f, 1f, 0f), new(0f, 1f, 0f),
            new(0f, 0f, 1f), new(1f, 0f, 1f), new(1f, 1f, 1f), new(0f, 1f, 1f),
        };
        int[] indices =
        {
            0, 1, 2, 0, 2, 3, 4, 6, 5, 4, 7, 6,
            0, 5, 1, 0, 4, 5, 1, 6, 2, 1, 5, 6,
            2, 7, 3, 2, 6, 7, 3, 4, 0, 3, 7, 4,
        };
        text.Append("case mesh\n");
        Line(text, "vertices", vertices.Length.ToString(CultureInfo.InvariantCulture));
        for (int i = 0; i < vertices.Length; i++)
        {
            text.Append("vertex ").Append(i).Append(' ')
                .Append(F(vertices[i].X)).Append(' ')
                .Append(F(vertices[i].Y)).Append(' ')
                .Append(F(vertices[i].Z)).Append('\n');
        }
        Line(text, "triangles", (indices.Length / 3).ToString(CultureInfo.InvariantCulture));
        for (int t = 0; t < indices.Length; t += 3)
        {
            text.Append("triangle ").Append(t / 3).Append(' ')
                .Append(indices[t]).Append(' ')
                .Append(indices[t + 1]).Append(' ')
                .Append(indices[t + 2]).Append('\n');
        }
        ShapeId mesh = backend.CreateMeshShape(vertices, indices);
        if (!mesh.IsValid)
            throw new InvalidOperationException("the cube mesh did not cook");
        Line(text, "volume", F(backend.GetShapeVolume(mesh)));
        backend.ReleaseShape(mesh);
    }

    // The compound a linkset builds (JoltPrim.cs 2083-2131,
    // JoltPhysicsBackend.cs 1792-1834): two children, each a live hull, the
    // root at the origin and the child at (2, 0, 0), both identity, with the
    // child user data a contact report names the prim by. The record carries
    // the compound's own index bits, its wrapper flag, its reference count
    // and its ordered child user data, read back from the backend's table,
    // and the native sub-shape readback of what the cooked compound itself
    // holds.
    static void AppendLinksetCompoundCase(StringBuilder text, JoltPhysicsBackend backend)
    {
        System.Numerics.Vector3[] tetra =
        {
            new(0f, 0f, 0f), new(1f, 0f, 0f), new(0f, 1f, 0f), new(0f, 0f, 1f),
        };
        ShapeId root = backend.CreateConvexHullShape(tetra);
        ShapeId child = backend.CreateConvexHullShape(tetra);
        if (!root.IsValid || !child.IsValid)
            throw new InvalidOperationException("a tetrahedron hull did not cook");
        var kids = new[]
        {
            new CompoundChild
            {
                Shape = root,
                Position = System.Numerics.Vector3.Zero,
                Orientation = System.Numerics.Quaternion.Identity,
                UserData = 1001,
            },
            new CompoundChild
            {
                Shape = child,
                Position = new System.Numerics.Vector3(2f, 0f, 0f),
                Orientation = System.Numerics.Quaternion.Identity,
                UserData = 1002,
            },
        };
        ShapeId compound = backend.CreateCompoundShape(kids);
        if (!compound.IsValid)
            throw new InvalidOperationException("the linkset compound did not cook");
        (int IndexBits, uint[] UserData, bool IsWrapper, int RefCount) state =
            CompoundState(backend, compound);
        text.Append("case linkset-compound\n");
        AppendLinksetChildInputs(text, tetra, kids);
        Line(text, "index_bits", state.IndexBits.ToString(CultureInfo.InvariantCulture));
        text.Append("wrapper ").Append(state.IsWrapper ? "true" : "false").Append('\n');
        Line(text, "ref_count", state.RefCount.ToString(CultureInfo.InvariantCulture));
        text.Append("child_user_data");
        foreach (uint data in state.UserData)
            text.Append(' ').Append(data.ToString(CultureInfo.InvariantCulture));
        text.Append('\n');
        AppendNativeSubShapes(text, backend, compound);
        Line(text, "volume", F(backend.GetShapeVolume(compound)));
        // The release order CookCompound and its callers use: the hulls into
        // the compound, then the compound (445-473, 415-438).
        backend.ReleaseShape(root);
        backend.ReleaseShape(child);
        backend.ReleaseShape(compound);
    }

    // The same linkset compound with the child turned a quarter turn about Z
    // (JoltPhysicsBackend.cs 1792-1834 again). The base case's children are
    // both identity, so a cook that handed AddShape2 the identity instead of
    // the child's orientation would leave every recorded bit there
    // unchanged; the non-identity child orientation here and the native
    // readback below it make the stored orientation observable. A compound's
    // volume is the sum of its children wherever they sit, so the volume
    // stays the two tetrahedra's sum.
    static void AppendLinksetCompoundRotatedCase(StringBuilder text, JoltPhysicsBackend backend)
    {
        System.Numerics.Vector3[] tetra =
        {
            new(0f, 0f, 0f), new(1f, 0f, 0f), new(0f, 1f, 0f), new(0f, 0f, 1f),
        };
        ShapeId root = backend.CreateConvexHullShape(tetra);
        ShapeId child = backend.CreateConvexHullShape(tetra);
        if (!root.IsValid || !child.IsValid)
            throw new InvalidOperationException("a tetrahedron hull did not cook");
        var kids = new[]
        {
            new CompoundChild
            {
                Shape = root,
                Position = System.Numerics.Vector3.Zero,
                Orientation = System.Numerics.Quaternion.Identity,
                UserData = 1001,
            },
            new CompoundChild
            {
                Shape = child,
                Position = new System.Numerics.Vector3(2f, 0f, 0f),
                Orientation = System.Numerics.Quaternion.CreateFromAxisAngle(
                    new System.Numerics.Vector3(0f, 0f, 1f), MathF.PI / 2f),
                UserData = 1002,
            },
        };
        ShapeId compound = backend.CreateCompoundShape(kids);
        if (!compound.IsValid)
            throw new InvalidOperationException("the rotated linkset compound did not cook");
        text.Append("case linkset-compound-rotated\n");
        AppendLinksetChildInputs(text, tetra, kids);
        AppendNativeSubShapes(text, backend, compound);
        Line(text, "volume", F(backend.GetShapeVolume(compound)));
        // The release order the base case uses: the hulls, then the compound.
        backend.ReleaseShape(root);
        backend.ReleaseShape(child);
        backend.ReleaseShape(compound);
    }

    // The child input lines one linkset case records: each child's hull
    // points, then the position, orientation and user data the case hands
    // CreateCompoundShape.
    static void AppendLinksetChildInputs(
        StringBuilder text,
        System.Numerics.Vector3[] hullPoints,
        CompoundChild[] kids)
    {
        for (int i = 0; i < kids.Length; i++)
        {
            text.Append("child ").Append(i).Append(" points ")
                .Append(hullPoints.Length.ToString(CultureInfo.InvariantCulture)).Append('\n');
            foreach (System.Numerics.Vector3 point in hullPoints)
            {
                text.Append("point ")
                    .Append(F(point.X)).Append(' ')
                    .Append(F(point.Y)).Append(' ')
                    .Append(F(point.Z)).Append('\n');
            }
            text.Append("position ")
                .Append(F(kids[i].Position.X)).Append(' ')
                .Append(F(kids[i].Position.Y)).Append(' ')
                .Append(F(kids[i].Position.Z)).Append('\n');
            text.Append("orientation ")
                .Append(F(kids[i].Orientation.X)).Append(' ')
                .Append(F(kids[i].Orientation.Y)).Append(' ')
                .Append(F(kids[i].Orientation.Z)).Append(' ')
                .Append(F(kids[i].Orientation.W)).Append('\n');
            Line(text, "user_data", kids[i].UserData.ToString(CultureInfo.InvariantCulture));
        }
    }

    sealed class HullCellApi
    {
        internal Type Candidate = null!;
        internal MethodInfo Counts = null!;
        internal MethodInfo Profiles = null!;
        internal MethodInfo Paths = null!;
        internal MethodInfo Finest = null!;
        internal MethodInfo Coarser = null!;
        internal MethodInfo Points = null!;
        internal MethodInfo Build = null!;
        internal MethodInfo MeshVolume = null!;
        internal MethodInfo Assess = null!;
        internal int MaxCells;
        internal double FineSpan;
    }

    static HullCellApi NewHullCellApi()
    {
        Type cells = typeof(JoltScene).Assembly
                .GetType("OpenSim.Region.PhysicsModules.Jolt.PrimHullCells")
            ?? throw new InvalidOperationException("PrimHullCells was not found");
        MethodInfo Require(string name) =>
            cells.GetMethod(name, Stat) ?? throw new InvalidOperationException(name + " was not found");
        return new HullCellApi
        {
            Candidate = cells.GetNestedType("Candidate", BindingFlags.NonPublic)
                ?? throw new InvalidOperationException("Candidate was not found"),
            Counts = Require("CandidateCellCounts"),
            Profiles = Require("ProfileSplits"),
            Paths = Require("PathSplits"),
            Finest = Require("FinestSpan"),
            Coarser = Require("CoarserCandidates"),
            Points = Require("CellPoints"),
            Build = Require("Build"),
            MeshVolume = Require("MeshVolume"),
            Assess = Require("AssessMesh"),
            MaxCells = (int)(cells.GetField("MaxCells", Stat)?.GetValue(null)
                ?? throw new InvalidOperationException("MaxCells")),
            FineSpan = (double)(cells.GetField("FineSpanDegrees", Stat)?.GetValue(null)
                ?? throw new InvalidOperationException("FineSpanDegrees")),
        };
    }

    // The build list AppendCells builds for the cells fixture: the fine 30/30
    // candidate when it fits MaxCells, then the coarser candidates, and the
    // counts CandidateCellCounts reports must agree with it.
    static List<object> HullCellBuild(HullCellApi api, PrimProfileRings rings)
    {
        object profiles = CellCall(api.Profiles, rings);
        object paths = CellCall(api.Paths, rings);
        var profileList = (IList)profiles;
        if (profileList.Count == 0)
            throw new InvalidOperationException("no profile split");
        object fineProfile = profileList[0];
        object finePath = CellCall(api.Finest, paths, api.FineSpan);
        object fine = Activator.CreateInstance(api.Candidate, Inst, null, Array.Empty<object>(), null)
            ?? throw new InvalidOperationException("candidate");
        SetMember(fine, "Profile", fineProfile);
        SetMember(fine, "Path", finePath);
        int fineCount = (int)Member(fine, "Count");
        bool fits = fineCount <= api.MaxCells;
        var extras = new List<object>();
        foreach (object item in (IEnumerable)CellCall(api.Coarser, profiles, paths, fine))
            extras.Add(item);
        var expected = new List<int>();
        if (fits)
            expected.Add(fineCount);
        else
            foreach (object extra in extras)
                expected.Add((int)Member(extra, "Count"));
        List<int> reflected = ReadInts(CellCall(api.Counts, rings));
        if (!expected.SequenceEqual(reflected))
            throw new InvalidOperationException("counts disagreed with CandidateCellCounts");
        var build = new List<object>();
        if (fits)
            build.Add(fine);
        build.AddRange(extras);
        if (build.Count == 0)
            throw new InvalidOperationException("no candidate");
        return build;
    }

    static List<List<System.Numerics.Vector3>> ReadCellPoints(
        HullCellApi api,
        PrimProfileRings rings,
        object candidate)
    {
        object raw = CellCall(api.Points, rings, candidate);
        if (raw is not Array rows || rows.Length == 0)
            throw new InvalidOperationException("cell points");
        var grid = new List<List<System.Numerics.Vector3>>();
        foreach (object row in rows)
        {
            if (row is not Array points)
                throw new InvalidOperationException("cell");
            var list = new List<System.Numerics.Vector3>();
            foreach (object point in points)
                list.Add((System.Numerics.Vector3)point);
            if (list.Count == 0)
                throw new InvalidOperationException("empty cell");
            grid.Add(list);
        }
        return grid;
    }

    // The digest the cells fixture records: every build candidate's cells,
    // the cell count, the point count and the little-endian point words.
    static string CellsDigest(List<List<System.Numerics.Vector3>>[] groups)
    {
        var bytes = new List<byte>();
        foreach (List<List<System.Numerics.Vector3>> cells in groups)
        {
            AddInt(bytes, cells.Count);
            foreach (List<System.Numerics.Vector3> cell in cells)
            {
                AddInt(bytes, cell.Count);
                foreach (System.Numerics.Vector3 point in cell)
                {
                    AddFloat(bytes, point.X);
                    AddFloat(bytes, point.Y);
                    AddFloat(bytes, point.Z);
                }
            }
        }
        return HashBytes(bytes.ToArray());
    }

    static ShapeId CookCompoundVia(
        IPhysicsBackend backend,
        System.Numerics.Vector3[][] cells,
        out int failed)
    {
        Type type = typeof(JoltScene).Assembly
                .GetType("OpenSim.Region.PhysicsModules.Jolt.PrimHullCells")
            ?? throw new InvalidOperationException("PrimHullCells was not found");
        MethodInfo cook = type.GetMethod("CookCompound", Stat)
            ?? throw new InvalidOperationException("CookCompound was not found");
        object[] args = { backend, cells, null };
        try
        {
            object result = cook.Invoke(null, args)
                ?? throw new InvalidOperationException("CookCompound returned null");
            failed = (int)args[2];
            return (ShapeId)result;
        }
        catch (TargetInvocationException exception)
        {
            throw exception.InnerException ?? exception;
        }
    }

    // The compound's registry state, read back through the backend's own
    // handle table: the index bits, the ordered child user data, the wrapper
    // flag and the reference count.
    static (int IndexBits, uint[] UserData, bool IsWrapper, int RefCount) CompoundState(
        JoltPhysicsBackend backend,
        ShapeId shape)
    {
        object table = Member(backend, "_shapes");
        MethodInfo tryGet = table.GetType().GetMethod("TryGet", Inst)
            ?? throw new InvalidOperationException("TryGet was not found");
        object[] args = { shape.Value, null };
        if (!(bool)tryGet.Invoke(table, args))
            throw new InvalidOperationException("shape " + shape.Value + " was not registered");
        object rec = args[1];
        const BindingFlags fields = BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic;
        uint[] userData = (uint[])rec.GetType().GetField("CompoundChildUserData", fields)?.GetValue(rec)
            ?? throw new InvalidOperationException("CompoundChildUserData");
        return (
            (int)rec.GetType().GetField("CompoundIndexBits", fields).GetValue(rec),
            userData,
            (bool)rec.GetType().GetField("IsWrapper", fields).GetValue(rec),
            (int)rec.GetType().GetField("RefCount", fields).GetValue(rec));
    }

    // The two joltc exports the native sub-shape readback needs. The binding
    // JoltPhysicsSharp 2.22.0 wraps GetNumSubShapes but not GetSubShape, and
    // the oracle must not add its own DllImport("joltc") without the
    // backend's resolver, so both exports resolve against the one native the
    // recording cooked on and are called through function pointers.
    [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
    private delegate uint NumSubShapesFn(IntPtr shape);

    [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
    private delegate void GetSubShapeFn(
        IntPtr shape,
        uint index,
        out IntPtr subShape,
        out NativeVec3 positionCOM,
        out NativeQuat rotation,
        out uint userData);

    // joltc's JPH_Vec3 and JPH_Quat: three and four floats, sequential.
    [StructLayout(LayoutKind.Sequential)]
    private struct NativeVec3
    {
        public float X;
        public float Y;
        public float Z;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct NativeQuat
    {
        public float X;
        public float Y;
        public float Z;
        public float W;
    }

    private static NumSubShapesFn s_numSubShapes;
    private static GetSubShapeFn s_getSubShape;

    static (NumSubShapesFn Num, GetSubShapeFn Get) SubShapeFunctions()
    {
        if (s_numSubShapes == null || s_getSubShape == null)
        {
            // The backend's Initialize has loaded the recorded joltc already;
            // loading the same path again returns the same handle, so the
            // exports resolve against the one native the recording cooked on.
            JoltNativeInfo info = JoltNative.EnsureLoaded(false);
            IntPtr handle = NativeLibrary.Load(info.Path);
            s_numSubShapes = Marshal.GetDelegateForFunctionPointer<NumSubShapesFn>(
                NativeLibrary.GetExport(handle, "JPH_CompoundShape_GetNumSubShapes"));
            s_getSubShape = Marshal.GetDelegateForFunctionPointer<GetSubShapeFn>(
                NativeLibrary.GetExport(handle, "JPH_CompoundShape_GetSubShape"));
        }
        return (s_numSubShapes, s_getSubShape);
    }

    // The compound's native joltc shape, through the backend's own handle
    // table (the same reflection the registry-state read uses): the record's
    // NativeShape wrapper carries the joltc pointer in its Handle.
    static IntPtr CompoundNative(JoltPhysicsBackend backend, ShapeId compound)
    {
        object table = Member(backend, "_shapes");
        MethodInfo tryGet = table.GetType().GetMethod("TryGet", Inst)
            ?? throw new InvalidOperationException("TryGet was not found");
        object[] args = { compound.Value, null };
        if (!(bool)tryGet.Invoke(table, args))
            throw new InvalidOperationException("shape " + compound.Value + " was not registered");
        object rec = args[1];
        const BindingFlags flags = BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic;
        object native = rec.GetType().GetField("NativeShape", flags)?.GetValue(rec)
            ?? throw new InvalidOperationException("NativeShape");
        PropertyInfo handle = native.GetType().GetProperty("Handle", flags)
            ?? throw new InvalidOperationException("Handle");
        return (IntPtr)handle.GetValue(native);
    }

    // Records one compound's native sub-shape state: the child count, then
    // per child the stored transform and user data, in the order the
    // compound was built. The transform is what Jolt holds, not what the
    // caller passed: a StaticCompoundShape shifts every child so the
    // mass-weighted center of mass sits at the compound's origin at
    // construction (StaticCompoundShape.cpp), and GetSubShape answers that
    // stored position. The user data is stored as passed. This is the only
    // readback of what AddShape2 received: the managed record copies just
    // the child user data (1807, 1818), and the volume bits cannot see the
    // placement at all.
    static void AppendNativeSubShapes(
        StringBuilder text,
        JoltPhysicsBackend backend,
        ShapeId compound)
    {
        (NumSubShapesFn num, GetSubShapeFn get) = SubShapeFunctions();
        IntPtr native = CompoundNative(backend, compound);
        uint count = num(native);
        Line(text, "native_children", count.ToString(CultureInfo.InvariantCulture));
        for (uint i = 0; i < count; i++)
        {
            get(native, i, out _, out NativeVec3 position, out NativeQuat rotation, out uint userData);
            string index = i.ToString(CultureInfo.InvariantCulture);
            text.Append("native_child ").Append(index).Append(" position ")
                .Append(F(position.X)).Append(' ').Append(F(position.Y)).Append(' ').Append(F(position.Z)).Append('\n');
            text.Append("native_child ").Append(index).Append(" orientation ")
                .Append(F(rotation.X)).Append(' ').Append(F(rotation.Y)).Append(' ')
                .Append(F(rotation.Z)).Append(' ').Append(F(rotation.W)).Append('\n');
            Line(text, "native_child " + index + " user_data",
                userData.ToString(CultureInfo.InvariantCulture));
        }
    }

    static object CellCall(MethodInfo method, params object[] args)
    {
        try
        {
            return method.Invoke(null, args) ?? throw new InvalidOperationException(method.Name + " returned null");
        }
        catch (TargetInvocationException exception)
        {
            throw exception.InnerException ?? exception;
        }
    }

    static void SetMember(object target, string name, object value)
    {
        FieldInfo field = target.GetType().GetField(name, Inst)
            ?? throw new InvalidOperationException(name + " was not found");
        field.SetValue(target, value);
    }

    static List<int> ReadInts(object value)
    {
        if (value is not IEnumerable sequence)
            throw new InvalidOperationException("counts were not a list");
        var list = new List<int>();
        foreach (object item in sequence)
            list.Add((int)item);
        return list;
    }

    static void Line(StringBuilder text, string key, string value)
    {
        text.Append(key).Append(' ').Append(value).Append('\n');
    }

    static void AddInt(List<byte> bytes, int value)
    {
        bytes.AddRange(BitConverter.GetBytes(value));
    }

    static void AddFloat(List<byte> bytes, float value)
    {
        bytes.AddRange(BitConverter.GetBytes(value));
    }
}