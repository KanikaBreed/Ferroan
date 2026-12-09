// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The hole a physical prim of shape type PRIM keeps, on the rate-0 harness
// (P3.71). Four one-metre prims at z=40 over flat 25 m terrain, buoyancy 1
// so each holds its place: a cut box (ProfileBegin 9375), a hollow box
// (ProfileHollow 25000), and the same two of shape type CONVEX, which are
// one hull and fill what the cells leave open. AddPrimShape (JoltScene.cs
// 1150-1183) cooks each through CookPrimShape (1217-1290): the two PRIM
// parts take the cells path (CookPrimCellsShared 1395-1456, CookPrimCells
// 1885-1932), the CONVEX parts one hull. Each actor's mass bits are read
// after its AddPart: _shapeKind, _hullCount, _massVolume and _massFactor
// (JoltPrim.cs 369-424, 1285-1450). Each shape line also carries the
// material and rotation read back from the actor itself — density,
// friction, restitution, gravity modifier and quaternion (JoltPrim.cs
// 1292, 1382, 1392, 1436; the Orientation property at 1066 returns the
// _orientation the constructor stored at 228) — so a replay reads what
// the harness gave each part, not literals of its own. The rays are
// synchronous backend RayCastAll casts on the Static|Dynamic filter,
// each over a span of three:
// one from the side, one down the middle and one down 0.4 m east of the
// middle, plus one down each corner 0.3 m off the middle. Each cut box also
// gets one down its notch, the triangular wedge ProfileBegin 9375 removes
// through the full height. A ray down a hollow box's middle misses and a
// ray down a cut box's notch misses: the holes stay open. The same rays on
// the convex hulls hit: a single outer hull is a failed match for this
// default-type prim. Two reads must match. It writes
// fixtures/jolt-record/prim-cells.txt. The pinned checkout is not modified.

using System.Text;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Region.PhysicsModules.Jolt;
using OpenSim.Region.PhysicsModules.Jolt.Backend;
using OpenSim.Region.PhysicsModules.Jolt.Harness;
using OpenSim.Region.PhysicsModules.SharedBase;

namespace Ferroan.JoltConfigOracle;

static partial class RecordOracle
{
    // The prims the scenario places: kind, local id, the PrimitiveBaseShape
    // each is added as, its shape type, and its position. Every part is
    // physical with buoyancy 1, so each is a dynamic body that holds its
    // place on the rate-0 harness.
    static readonly (string Kind, uint Local, Func<PrimitiveBaseShape> Shape, byte ShapeType, Vector3 Position)[] CellShapes =
    {
        ("cut-box", 7501u, CutBox, (byte)PhysShapeType.prim, new Vector3(64.5f, 160.5f, 40f)),
        ("hollow-box", 7502u, HollowBox, (byte)PhysShapeType.prim, new Vector3(80.5f, 160.5f, 40f)),
        ("cut-box-convex", 7503u, CutBox, (byte)PhysShapeType.convex, new Vector3(96.5f, 160.5f, 40f)),
        ("hollow-box-convex", 7504u, HollowBox, (byte)PhysShapeType.convex, new Vector3(112.5f, 160.5f, 40f)),
    };

    const float CellSize = 1f;

    static PrimitiveBaseShape CutBox()
    {
        PrimitiveBaseShape pbs = PrimitiveBaseShape.CreateBox();
        pbs.ProfileBegin = 9375;
        return pbs;
    }

    static PrimitiveBaseShape HollowBox()
    {
        PrimitiveBaseShape pbs = PrimitiveBaseShape.CreateBox();
        pbs.ProfileHollow = 25000;
        return pbs;
    }

    // The rays each prim gets: from the side, down the middle, down 0.4 m
    // east of the middle (the camera-shapes pattern), and down each of the
    // four corners 0.3 m off the middle. Each cut box also gets one down its
    // notch: ProfileBegin 9375 removes the triangular wedge whose section is
    // (0, 0), (0.5, -1.5) and (-1, -1.5) at 2 x 3 x 4 (the cells fixture's
    // cut box, two 8-point cells of 7.5 and 12 cubic metres), which at one
    // metre is the wedge (0, 0), (0.25, -0.5) and (-0.5, -0.5) through the
    // full height. A ray at 0.1 m west and 0.35 m south of the middle is
    // inside that wedge on the cells and on the convex hull.
    static List<(string Name, Vector3 Origin, Vector3 Direction, float Length)> CellRays(
        string kind, uint local, Vector3 at)
    {
        var rays = new List<(string, Vector3, Vector3, float)>
        {
            ($"side-{local}", new Vector3(at.X - 4f, at.Y, at.Z), new Vector3(1f, 0f, 0f), 4f),
            ($"middle-{local}", new Vector3(at.X, at.Y, 50f), new Vector3(0f, 0f, -1f), 30f),
            ($"wall-{local}", new Vector3(at.X + 0.4f, at.Y, 50f), new Vector3(0f, 0f, -1f), 30f),
            ($"ne-{local}", new Vector3(at.X + 0.3f, at.Y + 0.3f, 50f), new Vector3(0f, 0f, -1f), 30f),
            ($"nw-{local}", new Vector3(at.X - 0.3f, at.Y + 0.3f, 50f), new Vector3(0f, 0f, -1f), 30f),
            ($"se-{local}", new Vector3(at.X + 0.3f, at.Y - 0.3f, 50f), new Vector3(0f, 0f, -1f), 30f),
            ($"sw-{local}", new Vector3(at.X - 0.3f, at.Y - 0.3f, 50f), new Vector3(0f, 0f, -1f), 30f),
        };
        if (kind.StartsWith("cut-box", StringComparison.Ordinal))
        {
            rays.Add(($"notch-{local}", new Vector3(at.X - 0.1f, at.Y - 0.35f, 50f), new Vector3(0f, 0f, -1f), 30f));
        }
        return rays;
    }

    const int CellRaySpan = 3;
    const int CellHeartbeats = 2;

    static string PrimCellsText()
    {
        string first = CapturePrimCells();
        string second = CapturePrimCells();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("prim cells recording differed between two reads");
        return first;
    }

    static string CapturePrimCells()
    {
        var text = new StringBuilder("format 1\n");
        text.Append("scenario prim-cells\n");
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("source JoltScene.cs 1150-1183 1217-1290 1395-1500 1546-1700 1885-1951\n");
        text.Append("prim JoltPrim.cs 240-270 369-424 1285-1450\n");
        text.Append("backend JoltPhysicsBackend.cs 1743-1756 1836-1864 2693-2701\n");
        text.Append("terrain 41C80000\n");
        // Static | Dynamic: the prims are dynamic bodies and the terrain
        // stays out of the filter, so a ray down an open hole misses.
        text.Append("filter ").Append((uint)(QueryFilter.Static | QueryFilter.Dynamic)).Append('\n');
        var rays = new List<(string Name, Vector3 Origin, Vector3 Direction, float Length)>();
        // The shape lines are buffered so each can carry the material the
        // harness's actor holds after its add, read back below.
        var shapes = new List<string>();
        foreach (var (kind, local, shape, shapeType, position) in CellShapes)
        {
            PrimitiveBaseShape pbs = shape();
            shapes.Add($"shape {local} kind {kind} profile {pbs.ProfileCurve} path {pbs.PathCurve} begin {pbs.ProfileBegin} end {pbs.ProfileEnd} hollow {pbs.ProfileHollow} physical 1 buoyancy 1 convex {(shapeType == (byte)PhysShapeType.convex ? 1 : 0)} size {F(CellSize)} {F(CellSize)} {F(CellSize)} pos {F(position.X)} {F(position.Y)} {F(position.Z)} scale 100 100");
            rays.AddRange(CellRays(kind, local, position));
        }
        var masses = new List<string>();
        var materials = new List<string>();
        var answers = new string[rays.Count][];
        var scenario = new Scenario
        {
            Name = "prim-cells", DefaultDuration = _ => CellHeartbeats / 11f,
            World = _ => (Enumerable.Repeat(25f, 256 * 256).ToArray(), 20f),
            Setup = run =>
            {
                if (run.Mesher == null)
                    throw new InvalidOperationException("the harness scene has no mesher");
                for (int i = 0; i < CellShapes.Length; i++)
                {
                    (string Kind, uint Local, Func<PrimitiveBaseShape> Shape, byte ShapeType, Vector3 Position) cell = CellShapes[i];
                    PrimitiveBaseShape pbs = cell.Shape();
                    Quaternion rotation = Quaternion.Identity;
                    PhysicsActor actor = cell.ShapeType == (byte)PhysShapeType.prim
                        ? run.AddPart(pbs, new Vector3(CellSize), cell.Position, rotation, true, cell.Local)
                        : run.AsSimulatorAdds(run.PhysicsScene.AddPrimShape("harness part", pbs, cell.Position,
                            new Vector3(CellSize), rotation, true, false, cell.ShapeType, cell.Local));
                    actor.Buoyancy = 1f;
                    // The material and rotation the actor holds after its add,
                    // read back from it (JoltPrim.cs 1292, 1382, 1392, 1436;
                    // Orientation at 1066), so the replay reads what the
                    // harness gave each part.
                    Quaternion held = (Quaternion)Member(actor, "Orientation");
                    materials.Add($"density {F((float)Member(actor, "Density"))} friction {F((float)Member(actor, "Friction"))} restitution {F((float)Member(actor, "Restitution"))} gravity {F((float)Member(actor, "GravModifier"))} rot {F(held.X)} {F(held.Y)} {F(held.Z)} {F(held.W)}");
                    // The mass bits the cook left on the actor (JoltPrim.cs
                    // 421-424): the hull count, the real volume, the factor
                    // over the cooked shape's own, and the kind, whose cell
                    // count is the winning candidate's.
                    masses.Add($"mass {cell.Local} hulls {Member(actor, "HullCount")} volume {D((double)Member(actor, "_massVolume"))} factor {F((float)Member(actor, "_massFactor"))} kind {Member(actor, "_shapeKind")}");
                    run.Actor = actor;
                }
                run.ActorSize = new Vector3(CellSize);
            },
            Input = run =>
            {
                if (run.Heartbeats != 1)
                    return;
                var backend = (IPhysicsBackend)Member(run.PhysicsScene, "_backend");
                var filter = QueryFilter.Static | QueryFilter.Dynamic;
                for (int i = 0; i < rays.Count; i++)
                {
                    (string Name, Vector3 Origin, Vector3 Direction, float Length) ray = rays[i];
                    RayHit[] hits = new RayHit[CellRaySpan];
                    // The backend's casts take System.Numerics vectors; the
                    // scene surface above takes the OpenMetaverse ones.
                    var start = new System.Numerics.Vector3(ray.Origin.X, ray.Origin.Y, ray.Origin.Z);
                    var direction = new System.Numerics.Vector3(ray.Direction.X, ray.Direction.Y, ray.Direction.Z);
                    int n = backend.RayCastAll(start, direction, ray.Length, filter, hits);
                    if (n > CellRaySpan)
                        throw new InvalidOperationException("ray " + ray.Name + " answered past its span");
                    var lines = new List<string> { $"span {CellRaySpan} {n}" };
                    for (int k = 0; k < n; k++)
                    {
                        RayHit hit = hits[k];
                        lines.Add($"hit {hit.Body.Value} {hit.UserData} {hit.ChildUserData} {F(hit.Distance)} {F(hit.Point.X)} {F(hit.Point.Y)} {F(hit.Point.Z)} {F(hit.Normal.X)} {F(hit.Normal.Y)} {F(hit.Normal.Z)}");
                    }
                    answers[i] = lines.ToArray();
                }
            },
        };
        Harness.Run(scenario, new HarnessOptions { RateHz = 11, PhysicsRateHz = 0, Duration = CellHeartbeats / 11f, WarmUpStep = false });
        for (int i = 0; i < CellShapes.Length; i++)
            text.Append(shapes[i]).Append(' ').Append(materials[i]).Append('\n');
        foreach (string mass in masses)
            text.Append(mass).Append('\n');
        for (int i = 0; i < rays.Count; i++)
        {
            (string Name, Vector3 Origin, Vector3 Direction, float Length) ray = rays[i];
            text.Append($"ray {ray.Name} origin {F(ray.Origin.X)} {F(ray.Origin.Y)} {F(ray.Origin.Z)} dir {F(ray.Direction.X)} {F(ray.Direction.Y)} {F(ray.Direction.Z)} len {F(ray.Length)}\n");
            if (answers[i] == null)
                throw new InvalidOperationException("ray " + ray.Name + " was not cast");
            foreach (string line in answers[i])
                text.Append(line).Append('\n');
        }
        return text.ToString().Replace("\r\n", "\n");
    }
}