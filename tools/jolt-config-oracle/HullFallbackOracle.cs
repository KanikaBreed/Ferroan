// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// The single hull a physical prim of shape type PRIM keeps when its cells
// cook fails (P3.72). Three one-metre prims whose cells cannot form a
// compound — an equilateral-triangle prism, a path-scaled box and a sheared
// box, each convex, so `PrimHullCells.Build` accepts a one-cell winner and
// `CookPrimCells` refuses it (JoltScene.cs 1907-1908) — beside the cut box
// whose cells do cook (two cells, the P3.71 control), on the rate-0 harness
// (PhysicsRateHz = 0, two heartbeats) at z = 40 over flat 25 m terrain,
// physical with buoyancy 1 so each holds its place. AddPart (the
// seven-argument AddPrimShape, PhysShapeType.prim, JoltScene.cs 1150-1183)
// cooks each through CookPrimShape (1217-1290): cellsWanted is true for all
// four (1293), the shared cells attempt refuses the convex three into
// `_notCells` (1294-1303) and CookMeshShapeCore (1546-1716) refuses their
// cells again, so each falls to 1709-1712: `CreateConvexHullShape(points)`
// over the mesher's points, kind "hull(mesher)", one hull, `_massVolume` 0.
// Each part's lines carry the measured facts, read off the live actor after
// its add (JoltPrim.cs 369-424, 1285-1450): the `PrimHullCells.Build`
// verdict for the part's own rings and whole-mesh volume (the pinned Build
// called as the scene calls it, on the scene's backend — success, failure,
// the pairs cooked, the winner's sector, span, pieces, spans, cells, cell
// volume and ratio), the mesher's vertex count at the scene's MeshLod 32 and
// the cooked shape's volume and created mass through the backend, the
// material and rotation read back from the actor itself (JoltPrim.cs 1292,
// 1382, 1392, 1436; the Orientation property at 1066), and the cook's mass
// bits: HullCount, `_massVolume` and `_massFactor`. The scene's
// PrimCellShapesCooked counter and its HullNotices close the file: only the
// cut box increments the counter, and no notice fires — the convex three
// were refused one cell at a time, silently, and no build or cook failure
// text was ever logged for them. The rays are synchronous backend RayCastAll
// casts on the Static|Dynamic filter, each over a span of three, the P3.71
// pattern: from the side, down the middle, down 0.4 m east of the middle and
// down each corner 0.3 m off the middle; the cut box also gets one down its
// notch. Two reads must match.
// It writes fixtures/jolt-record/hull-fallback.txt. The pinned checkout is
// not modified.

using System.Globalization;
using System.Reflection;
using System.Text;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Region.PhysicsModules.Jolt;
using OpenSim.Region.PhysicsModules.Jolt.Backend;
using OpenSim.Region.PhysicsModules.Jolt.Harness;
using OpenSim.Region.PhysicsModules.Meshing;
using OpenSim.Region.PhysicsModules.SharedBase;

namespace Ferroan.JoltConfigOracle;

static partial class RecordOracle
{
    // The parts the scenario places: kind, local id, the PrimitiveBaseShape
    // each is added as, its size and its position. Every part is physical of
    // shape type PRIM with buoyancy 1, so each is a dynamic body that holds
    // its place on the rate-0 harness. The three convex parts are the
    // fallback; the cut box is the cells control.
    static readonly (string Kind, uint Local, Func<PrimitiveBaseShape> Shape, Vector3 Size, Vector3 Position)[] HullFallbackShapes =
    {
        ("prism", 7601u, FallbackPrism, new Vector3(1f), new Vector3(64.5f, 160.5f, 40f)),
        ("taper-box", 7602u, FallbackTaperBox, new Vector3(1f), new Vector3(80.5f, 160.5f, 40f)),
        ("shear-box", 7603u, FallbackShearBox, new Vector3(1f), new Vector3(96.5f, 160.5f, 40f)),
        ("cut-box", 7604u, FallbackCutBox, new Vector3(1f), new Vector3(112.5f, 160.5f, 40f)),
    };

    const int FallbackRayLimit = 3;
    const int FallbackHeartbeats = 2;
    const float FallbackLod = 32f;

    static PrimitiveBaseShape FallbackPrism()
    {
        PrimitiveBaseShape pbs = PrimitiveBaseShape.CreateBox();
        pbs.ProfileShape = ProfileShape.EquilateralTriangle;
        return pbs;
    }

    static PrimitiveBaseShape FallbackTaperBox()
    {
        PrimitiveBaseShape pbs = PrimitiveBaseShape.CreateBox();
        pbs.PathScaleX = 50;
        pbs.PathScaleY = 150;
        return pbs;
    }

    static PrimitiveBaseShape FallbackShearBox()
    {
        PrimitiveBaseShape pbs = PrimitiveBaseShape.CreateBox();
        pbs.PathShearX = 40;
        pbs.PathShearY = 216;
        return pbs;
    }

    static PrimitiveBaseShape FallbackCutBox()
    {
        PrimitiveBaseShape pbs = PrimitiveBaseShape.CreateBox();
        pbs.ProfileBegin = 9375;
        return pbs;
    }

    // The rays each part gets: the P3.71 pattern — from the side, down the
    // middle, down 0.4 m east of the middle and down each corner 0.3 m off
    // the middle — plus one down the cut box's notch, the triangular wedge
    // ProfileBegin 9375 removes through the full height.
    static List<(uint Local, string Name, Vector3 Origin, Vector3 Direction, float Length)> FallbackRays(
        uint local, string kind, Vector3 at)
    {
        var rays = new List<(uint, string, Vector3, Vector3, float)>
        {
            (local, $"side-{local}", new Vector3(at.X - 4f, at.Y, at.Z), new Vector3(1f, 0f, 0f), 4f),
            (local, $"middle-{local}", new Vector3(at.X, at.Y, 50f), new Vector3(0f, 0f, -1f), 30f),
            (local, $"wall-{local}", new Vector3(at.X + 0.4f, at.Y, 50f), new Vector3(0f, 0f, -1f), 30f),
            (local, $"ne-{local}", new Vector3(at.X + 0.3f, at.Y + 0.3f, 50f), new Vector3(0f, 0f, -1f), 30f),
            (local, $"nw-{local}", new Vector3(at.X - 0.3f, at.Y + 0.3f, 50f), new Vector3(0f, 0f, -1f), 30f),
            (local, $"se-{local}", new Vector3(at.X + 0.3f, at.Y - 0.3f, 50f), new Vector3(0f, 0f, -1f), 30f),
            (local, $"sw-{local}", new Vector3(at.X - 0.3f, at.Y - 0.3f, 50f), new Vector3(0f, 0f, -1f), 30f),
        };
        if (kind == "cut-box")
        {
            rays.Add((local, $"notch-{local}", new Vector3(at.X - 0.1f, at.Y - 0.35f, 50f), new Vector3(0f, 0f, -1f), 30f));
        }
        return rays;
    }

    internal static string HullFallbackText()
    {
        string first = CaptureHullFallback();
        string second = CaptureHullFallback();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("hull fallback recording differed between two reads");
        return first;
    }

    static string CaptureHullFallback()
    {
        var text = new StringBuilder("format 1\n");
        text.Append("scenario hull-fallback\n");
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("source_dispatch JoltScene.cs 1150-1183 1217-1310 1546-1716 1884-1928\n");
        text.Append("source_cells PrimHullCells.cs 123-179\n");
        text.Append("source_prim JoltPrim.cs 240-270 369-424 1285-1450\n");
        text.Append("source_backend JoltPhysicsBackend.cs 1743-1756 2192-2199 2693-2701\n");
        text.Append("source_rings Meshmerizer.cs 786-814\n");
        text.Append("rate_hz 11\n");
        text.Append("physics_rate_hz 0\n");
        text.Append("terrain 41C80000\n");
        // Static | Dynamic: the prims are dynamic bodies and the terrain
        // stays out of the filter, so a ray a hull does not cover misses
        // instead of answering on the ground.
        text.Append("filter ").Append((uint)(QueryFilter.Static | QueryFilter.Dynamic)).Append('\n');
        text.Append("lod ").Append(((int)FallbackLod).ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("parts ").Append(HullFallbackShapes.Length.ToString(CultureInfo.InvariantCulture)).Append('\n');
        var rays = new List<(uint Local, string Name, Vector3 Origin, Vector3 Direction, float Length)>();
        foreach ((string kind, uint local, _, _, Vector3 position) in HullFallbackShapes)
            rays.AddRange(FallbackRays(local, kind, position));
        var answers = new string[rays.Count][];
        var sceneReadings = new int[2];
        // The shape lines are buffered so each can carry the material the
        // harness's actor holds after its add, read back below.
        var shapes = new List<string>();
        var builds = new List<string>();
        var masses = new List<string>();
        var cooks = new List<string>();
        var scenario = new Scenario
        {
            Name = "hull-fallback",
            Description = "Three one-metre physical PRIM parts whose cells cook fails (a one-cell Build winner) keep the single hull of the mesher's points, beside the cut box whose cells cook as two; the scene's cell counter moves once and no hull notice fires.",
            DefaultDuration = _ => FallbackHeartbeats / 11f,
            World = _ => (Enumerable.Repeat(25f, 256 * 256).ToArray(), 20f),
            Setup = run =>
            {
                IMesher mesher = run.Mesher ?? throw new InvalidOperationException("the harness scene has no mesher");
                if (mesher is not IMesherShapeData shapeData)
                    throw new InvalidOperationException("the harness scene has no shape-data mesher");
                if (run.PhysicsScene is not JoltScene scene)
                    throw new InvalidOperationException("the fallback scene was not Jolt");
                var backend = (IPhysicsBackend)Member(scene, "_backend");
                MethodInfo volumeMethod = backend.GetType().GetMethod("GetShapeVolume", Inst)
                    ?? throw new InvalidOperationException("GetShapeVolume is missing");
                HullCellApi api = NewHullCellApi();
                foreach ((string kind, uint local, Func<PrimitiveBaseShape> make, Vector3 size, Vector3 position) in HullFallbackShapes)
                {
                    PrimitiveBaseShape pbs = make();
                    PhysicsActor actor = run.AddPart(pbs, size, position, Quaternion.Identity, true, local);
                    if (actor == null)
                        throw new InvalidOperationException("the part " + kind + " has no actor");
                    actor.Buoyancy = 1f;
                    run.Actor = actor;
                    run.ActorSize = size;
                    Quaternion held = (Quaternion)Member(actor, "Orientation");
                    var shape = new StringBuilder();
                    shape.Append("shape ").Append(local.ToString(CultureInfo.InvariantCulture))
                        .Append(" kind ").Append(kind)
                        .Append(" profile ").Append(pbs.ProfileCurve.ToString(CultureInfo.InvariantCulture))
                        .Append(" path ").Append(pbs.PathCurve.ToString(CultureInfo.InvariantCulture))
                        .Append(" begin ").Append(pbs.ProfileBegin.ToString(CultureInfo.InvariantCulture))
                        .Append(" end ").Append(pbs.ProfileEnd.ToString(CultureInfo.InvariantCulture))
                        .Append(" path_begin ").Append(pbs.PathBegin.ToString(CultureInfo.InvariantCulture))
                        .Append(" path_end ").Append(pbs.PathEnd.ToString(CultureInfo.InvariantCulture))
                        .Append(" hollow ").Append(pbs.ProfileHollow.ToString(CultureInfo.InvariantCulture))
                        .Append(" scale ").Append(pbs.PathScaleX.ToString(CultureInfo.InvariantCulture)).Append(' ').Append(pbs.PathScaleY.ToString(CultureInfo.InvariantCulture))
                        .Append(" shear ").Append(pbs.PathShearX.ToString(CultureInfo.InvariantCulture)).Append(' ').Append(pbs.PathShearY.ToString(CultureInfo.InvariantCulture))
                        .Append(" twist ").Append(pbs.PathTwist.ToString(CultureInfo.InvariantCulture)).Append(' ').Append(pbs.PathTwistBegin.ToString(CultureInfo.InvariantCulture))
                        .Append(" taper ").Append(pbs.PathTaperX.ToString(CultureInfo.InvariantCulture)).Append(' ').Append(pbs.PathTaperY.ToString(CultureInfo.InvariantCulture))
                        .Append(" skew ").Append(pbs.PathSkew.ToString(CultureInfo.InvariantCulture))
                        .Append(" radius ").Append(pbs.PathRadiusOffset.ToString(CultureInfo.InvariantCulture))
                        .Append(" rev ").Append(pbs.PathRevolutions.ToString(CultureInfo.InvariantCulture))
                        .Append(" physical 1 buoyancy 1 convex 0")
                        .Append(" size ").Append(F(size.X)).Append(' ').Append(F(size.Y)).Append(' ').Append(F(size.Z))
                        .Append(" pos ").Append(F(position.X)).Append(' ').Append(F(position.Y)).Append(' ').Append(F(position.Z))
                        .Append(" density ").Append(F((float)Member(actor, "Density")))
                        .Append(" friction ").Append(F((float)Member(actor, "Friction")))
                        .Append(" restitution ").Append(F((float)Member(actor, "Restitution")))
                        .Append(" gravity ").Append(F((float)Member(actor, "GravModifier")))
                        .Append(" rot ").Append(F(held.X)).Append(' ').Append(F(held.Y)).Append(' ').Append(F(held.Z)).Append(' ').Append(F(held.W));
                    shapes.Add(shape.ToString());
                    // The verdict the scene's own CookPrimCells took: the
                    // part's rings and the whole mesh's volume, through the
                    // pinned Build on the scene's backend (1899-1905). The
                    // convex three must come back successful with a one-cell
                    // winner, which is what CookPrimCells refuses
                    // (1907-1908); the cut box must come back with its two
                    // cells. Build keeps nothing it cooks (117-121, 416-438).
                    if (!shapeData.TryGetPrimProfileRings("jolt-prim", pbs, size, FallbackLod, out PrimProfileRings rings))
                        throw new InvalidOperationException(kind + " rings failed");
                    IMesh whole = mesher.CreateMesh("jolt-prim", pbs, size, FallbackLod, true, false, false)
                        ?? throw new InvalidOperationException("the mesher returned no whole mesh for " + kind);
                    float[] wholeVertices = whole.getVertexListAsFloat()
                        ?? throw new InvalidOperationException("the whole mesh has no vertices");
                    int[] wholeIndices = whole.getIndexListAsInt()
                        ?? throw new InvalidOperationException("the whole mesh has no indices");
                    if (wholeVertices.Length < 12 || wholeIndices.Length < 3)
                        throw new InvalidOperationException("the whole mesh geometry is unusable");
                    double meshVolume = (double)CellCall(api.MeshVolume, wholeVertices, wholeIndices);
                    object set = CellCall(api.Build, backend, rings, meshVolume);
                    bool success = (bool)Member(set, "Success");
                    string failure = (string)Member(set, "Failure");
                    var build = new StringBuilder();
                    build.Append("build ").Append(local.ToString(CultureInfo.InvariantCulture))
                        .Append(" mesh_volume ").Append(D(meshVolume))
                        .Append(" success ").Append(success ? "1" : "0").Append(" failure ")
                        .Append(string.IsNullOrEmpty(failure) ? "-" : failure)
                        .Append(" pairs_cooked ")
                        .Append(((int)Member(set, "PairsCooked")).ToString(CultureInfo.InvariantCulture))
                        .Append(" coarsened ").Append((bool)Member(set, "Coarsened") ? "1" : "0");
                    int cells = -1;
                    if (success)
                    {
                        System.Numerics.Vector3[][] cellSet = (System.Numerics.Vector3[][])Member(set, "Cells");
                        cells = cellSet.Length;
                        build.Append(" winner sector ").Append(D((double)Member(set, "SectorDegrees")))
                            .Append(" span ").Append(D((double)Member(set, "SpanDegrees")))
                            .Append(" pieces ").Append(((int)Member(set, "Pieces")).ToString(CultureInfo.InvariantCulture))
                            .Append(" spans ").Append(((int)Member(set, "Spans")).ToString(CultureInfo.InvariantCulture))
                            .Append(" cells ").Append(cells.ToString(CultureInfo.InvariantCulture))
                            .Append(" cells_volume ").Append(D((double)Member(set, "CellsVolume")))
                            .Append(" volume_ratio ").Append(D((double)Member(set, "VolumeRatio")));
                    }
                    builds.Add(build.ToString());
                    // The cook facts the fall-through left on the actor
                    // (JoltPrim.cs 421-424): the hull count, the real volume,
                    // the factor over the cooked shape's own, and the kind.
                    // The route the file pins: the convex three are
                    // "hull(mesher)" with one hull and no weight volume, and
                    // the cut box is the cells compound.
                    string shapeKind = (string)Member(actor, "ShapeKind");
                    int hulls = (int)Member(actor, "HullCount");
                    double massVolume = (double)Member(actor, "_massVolume");
                    float massFactor = (float)Member(actor, "_massFactor");
                    bool fallback = kind != "cut-box";
                    if (fallback)
                    {
                        if (shapeKind != "hull(mesher)" || hulls != 1 || massVolume != 0.0)
                            throw new InvalidOperationException(kind + " cooked as " + shapeKind + " with " +
                                hulls.ToString(CultureInfo.InvariantCulture) + " hulls and volume " + D(massVolume));
                        if (!success || cells != 1)
                            throw new InvalidOperationException(kind + " build was refused or did not win one cell");
                    }
                    else if (!shapeKind.StartsWith("hulls(prim", StringComparison.Ordinal) || hulls != 2 || !success || cells != 2)
                    {
                        throw new InvalidOperationException("cut-box cooked as " + shapeKind + " with " +
                            hulls.ToString(CultureInfo.InvariantCulture) + " hulls");
                    }
                    masses.Add(string.Format(CultureInfo.InvariantCulture,
                        "mass {0} hulls {1} volume {2} factor {3} kind {4}",
                        local.ToString(CultureInfo.InvariantCulture),
                        hulls.ToString(CultureInfo.InvariantCulture),
                        D(massVolume),
                        F(massFactor),
                        shapeKind));
                    // The mesher's vertex count for the fallback hull's input:
                    // the non-physical mesh the scene extracts (JoltScene.cs
                    // 1600-1604), at the scene's MeshLod. And the cooked
                    // shape's own volume and the body's created mass through
                    // the backend (JoltPhysicsBackend.cs 2693-2701,
                    // 2192-2199) and the actor's Mass.
                    IMesh mesh = mesher.CreateMesh("jolt-prim", pbs, size, FallbackLod, false, false, false)
                        ?? throw new InvalidOperationException("the mesher returned nothing for " + kind);
                    float[] vertices = mesh.getVertexListAsFloat()
                        ?? throw new InvalidOperationException("the mesher mesh has no vertices");
                    int points = vertices.Length / 3;
                    if (points < 4)
                        throw new InvalidOperationException("the mesher gave " + kind + " " + points.ToString(CultureInfo.InvariantCulture) + " points");
                    float volume = (float)(volumeMethod.Invoke(backend, new object[] { Member(actor, "ShapeHandle") })
                        ?? throw new InvalidOperationException("GetShapeVolume returned nothing"));
                    if (!float.IsFinite(volume) || volume <= 0f)
                        throw new InvalidOperationException("the cooked volume was " + F(volume));
                    cooks.Add(string.Format(CultureInfo.InvariantCulture,
                        "cook {0} points {1} volume {2} mass {3}",
                        local.ToString(CultureInfo.InvariantCulture),
                        points.ToString(CultureInfo.InvariantCulture),
                        F(volume),
                        F(actor.Mass)));
                }
                // The scene's own read-outs: only the cut box cooked cells,
                // and no notice fired — a one-cell refusal is silent
                // (1907-1908), and no build or cook failure was logged.
                int cooked = (int)Member(scene, "PrimCellShapesCooked");
                if (cooked != 1)
                    throw new InvalidOperationException("the scene cooked " + cooked.ToString(CultureInfo.InvariantCulture) + " cell compounds");
                string[] notices = (string[])Member(scene, "HullNotices");
                if (notices.Length != 0)
                    throw new InvalidOperationException("the scene logged " + notices.Length.ToString(CultureInfo.InvariantCulture) + " hull notices");
                sceneReadings[0] = cooked;
                sceneReadings[1] = notices.Length;
            },
            Input = run =>
            {
                if (run.Heartbeats != 1)
                    return;
                var backend = (IPhysicsBackend)Member(run.PhysicsScene, "_backend");
                var filter = QueryFilter.Static | QueryFilter.Dynamic;
                for (int i = 0; i < rays.Count; i++)
                {
                    (uint Local, string Name, Vector3 Origin, Vector3 Direction, float Length) ray = rays[i];
                    RayHit[] hits = new RayHit[FallbackRayLimit];
                    // The backend's casts take System.Numerics vectors; the
                    // scene surface above takes the OpenMetaverse ones.
                    var start = new System.Numerics.Vector3(ray.Origin.X, ray.Origin.Y, ray.Origin.Z);
                    var direction = new System.Numerics.Vector3(ray.Direction.X, ray.Direction.Y, ray.Direction.Z);
                    int n = backend.RayCastAll(start, direction, ray.Length, filter, hits);
                    if (n > FallbackRayLimit)
                        throw new InvalidOperationException("ray " + ray.Name + " answered past its span");
                    var lines = new List<string> { $"span {FallbackRayLimit} {n}" };
                    for (int k = 0; k < n; k++)
                    {
                        RayHit hit = hits[k];
                        lines.Add($"hit {hit.Body.Value} {hit.UserData} {hit.ChildUserData} {F(hit.Distance)} {F(hit.Point.X)} {F(hit.Point.Y)} {F(hit.Point.Z)} {F(hit.Normal.X)} {F(hit.Normal.Y)} {F(hit.Normal.Z)}");
                    }
                    answers[i] = lines.ToArray();
                }
            },
        };
        Harness.Run(scenario, new HarnessOptions { RateHz = 11, PhysicsRateHz = 0, Duration = FallbackHeartbeats / 11f, WarmUpStep = false });
        int at = 0;
        for (int i = 0; i < HullFallbackShapes.Length; i++)
        {
            (string kind, uint local, _, Vector3 _, Vector3 position) = HullFallbackShapes[i];
            text.Append(shapes[i]).Append('\n');
            text.Append(builds[i]).Append('\n');
            text.Append(masses[i]).Append('\n');
            text.Append(cooks[i]).Append('\n');
            List<(uint, string, Vector3, Vector3, float)> partRays = FallbackRays(local, kind, position);
            foreach ((uint rayLocal, string name, Vector3 origin, Vector3 direction, float length) in partRays)
            {
                if (at >= rays.Count || rays[at].Local != local || answers[at] == null)
                    throw new InvalidOperationException("ray " + name + " was not cast");
                text.Append($"ray {name} origin {F(origin.X)} {F(origin.Y)} {F(origin.Z)} dir {F(direction.X)} {F(direction.Y)} {F(direction.Z)} len {F(length)}\n");
                foreach (string line in answers[at])
                    text.Append(line).Append('\n');
                at++;
            }
        }
        if (at != rays.Count)
            throw new InvalidOperationException("rays were written out of order");
        text.Append("cooked ").Append(sceneReadings[0].ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("notices ").Append(sceneReadings[1].ToString(CultureInfo.InvariantCulture)).Append('\n');
        return text.ToString().Replace("\r\n", "\n");
    }
}