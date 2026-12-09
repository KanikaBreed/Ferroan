// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// A cut child's cells inside a welded linkset (P3.12b). The root is a 1 m
// uncut box of density 1000; the child is a 2 m cut box (ProfileBegin 9375,
// the Q191 fixture's wedge) of shape type PRIM and density 500, east of the
// root. The child is twice the root on every side on purpose: at a size other
// than one metre the shared cook leaves it a scaled record over the unit cells,
// which takes no density at all, so only the weld's private re-cook
// (CookPrimCellsCopy, JoltScene.cs 1463-1495) can give its cells a density of
// their own. Both are physical with buoyancy 1 on the rate-0 harness, so
// each holds its place and every number below is static. The child joins as
// a part of its own and is linked in Setup; the first Simulate's
// DrainDirtyLinksets welds it (RebuildCompoundNow, JoltPrim.cs 2070-2131):
// its body is dropped, MakeShapePrivate (389-397) re-cooks its cells as a
// compound of its own (CookPrimCellsCopy JoltScene.cs 1463-1495, the branch a
// part that may not share takes at 1304-1309: the densities differ, so
// MayShareShape 378-380 is false), and the weld writes each cell hull's
// density (2106 and 2125 through SetShapeDensity's hull-list path,
// JoltPhysicsBackend.cs 2721-2742) before the compound is built.
//
// The recording carries the row's closes.
//
// - The cells inside the compound: the post-weld state and counts (the
//   child's body is gone and the root's body is one dynamic compound; the
//   live shape count is the lone count, because the re-cook releases the
//   scaled record and the unit compound under it (396) for the child's own
//   cells compound while CreateCompoundShape registers the linkset's at
//   2127 — two out, two in), the mass bits before and after
//   the weld (_massVolume, _massFactor, the hull count and the cells'
//   volume, which the re-cook keeps), and the shape density each part's
//   shape carries (GetShapeDensity, JoltPhysicsBackend.cs 2744-2756): the
//   root's one convex hull at the default 1000, the child's scaled record at
//   0 — a record that is neither a hull list nor a convex shape takes no
//   density — and, after the weld, the weld's own value for the child:
//   JoltShapeDensity (1000f, JoltPrim.cs 2061) times the child's physical
//   density over the root's times its _massFactor, the pin's own formula at
//   2125 evaluated with the pin's own fields, on hulls the re-cook cooked.
//   The root's stays 1000.
// - Scalar mass as distinct from whether the cut hole still obstructs: the
//   root's BodyMass after the weld is the LinksetMass sum (1346-1352) — the
//   two parts' own volumes times their own densities, which the oracle
//   checks equals the parts' own Mass added exactly, the rule
//   MassReadoutTests.cs 99-137 states — while the ray down the child's
//   notch misses everything on the Static|Dynamic filter: the scalar counts
//   the child's volume and the cells still leave the hole open. A single
//   outer hull would fill the notch and hit; a weld that dropped the child
//   from the sum would read the root's own mass alone.
// - Parent and child identity: every hit on the compound names the body's
//   user data (the root, 7601) and the struck child's (ResolveChildUserData,
//   JoltPhysicsBackend.cs 2273-2284, over the compound's child user data of
//   1792-1834): the root's own sub-shape answers 7601 as compound child
//   zero, the child's cells answer 7602. The side ray crosses both parts on
//   one query and carries the pattern in distance order, and the gap ray
//   between the two boxes misses, so the compound's layout is measured and
//   not assumed.
//
// The lines: `shape` places a part as Setup leaves it, carrying the material
// and rotation read back from the actor itself and its own local as its
// `link`; `state`, `counts`, `mass` and `shapedensity` are the readouts at
// the beats named; `link <beat> <child> <root>` is the membership change;
// `ray`, `span` and `hit` are the backend's RayCastAll casts (4670-4724) on
// the recorded filter, terrain out. The oracle throws if any assertion
// fails — the weld did not happen, the sum rule broke, the re-cook changed
// the cook's identity, the shape density is not the pin's formula's, a hole
// ray hit, an identity is wrong — so a recording can never carry a linkset
// that proves nothing. Two reads must match. It writes
// fixtures/jolt-record/linkset-cells.txt. The pinned checkout is not
// modified.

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
    const uint CellsRoot = 7601u;
    const uint CellsChild = 7602u;
    const int CellsHeartbeats = 2;
    const float CellsRootDensity = 1000f;
    const float CellsChildDensity = 500f;
    // JoltShapeDensity (JoltPrim.cs 2061): Jolt's default shape density,
    // what every cooked shape starts with and what the weld scales by.
    const float CellsJoltShapeDensity = 1000f;
    const int CellsRaySpan = 5;

    static readonly Vector3 CellsRootAt = new(64.5f, 176.5f, 40f);
    static readonly Vector3 CellsChildAt = new(67f, 176.5f, 40f);
    static readonly Vector3 CellsSize = new(1f, 1f, 1f);
    // The child is twice the root on every side. At a size other than one
    // metre the shared cook leaves it a scaled record over the unit cells,
    // and only the weld's private re-cook (CookPrimCellsCopy) gives it hulls
    // a density can be written into, so the recording has to be at a size
    // like this one or it cannot tell the two apart.
    static readonly Vector3 CellsChildSize = new(2f, 2f, 2f);

    // The wedge ProfileBegin 9375 removes is the profile's own triangle
    // through the full height (the Q191 fixture's cut box), scaled with the
    // part: at one metre it is (0, 0), (0.25, -0.5) and (-0.5, -0.5) from the
    // centre, so at two metres it is (0, 0), (0.5, -1) and (-1, -1). 0.2 m
    // west and 0.7 m south of the middle is inside it, and the ray down it
    // misses the cells.
    static readonly Vector3 CellsNotchAt = CellsChildAt + new Vector3(-0.2f, -0.7f, 0f);
    // 0.6 m northeast of the child's middle: solid on the cells (the wedge
    // is all at dy <= 0) and on any hull over them.
    static readonly Vector3 CellsNeAt = CellsChildAt + new Vector3(0.6f, 0.6f, 0f);
    // Halfway between the root's east face (65.0) and the child's west face
    // (66.0): empty space on the compound's layout.
    static readonly Vector3 CellsGapAt = new(65.5f, 176.5f, 50f);
    // Head-on across both parts at a latitude north of the wedge, at their
    // middle height: it meets the root's west face and then the child's
    // cells, each convex answering its entry only (the backend's
    // RayCastSettings default ignores back faces). 0.4 m north is 0.2 of the
    // child's two metres, the latitude the one-metre case read at.
    static readonly Vector3 CellsSideAt = new(62f, 176.9f, 40f);

    static string LinksetCellsText()
    {
        string first = CaptureLinksetCells();
        string second = CaptureLinksetCells();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("linkset-cells recording differed between two reads");
        return first;
    }

    static string CaptureLinksetCells()
    {
        var beats = new List<string>[CellsHeartbeats];
        for (int i = 0; i < beats.Length; i++)
            beats[i] = new List<string>();
        var shapes = new List<string>();
        var rays = new List<(string Name, Vector3 Origin, Vector3 Direction, float Length)>
        {
            ("root-top", new Vector3(CellsRootAt.X, CellsRootAt.Y, 50f), new Vector3(0f, 0f, -1f), 30f),
            ("child-ne", new Vector3(CellsNeAt.X, CellsNeAt.Y, 50f), new Vector3(0f, 0f, -1f), 30f),
            ("child-notch", new Vector3(CellsNotchAt.X, CellsNotchAt.Y, 50f), new Vector3(0f, 0f, -1f), 30f),
            ("gap", CellsGapAt, new Vector3(0f, 0f, -1f), 30f),
            ("side", CellsSideAt, new Vector3(1f, 0f, 0f), 8f),
        };
        var rayLines = new string[rays.Count][];
        var actors = new Dictionary<uint, PhysicsActor>();
        var backendRef = new IPhysicsBackend[1];
        // The pre-weld reads, kept to check the weld against: the mass line
        // fields must survive the re-cook and the shape densities are the
        // cook's defaults until the weld writes the child's.
        var preMass = new string[2];
        var preDensity = new float[2];

        void State(int beat, string name, uint local, PhysicsActor part)
        {
            bool body = BodyIsValid(part);
            Vector3 position = part.Position;
            Quaternion orientation = part.Orientation;
            Vector3 velocity = part.Velocity;
            Vector3 spin = part.RotationalVelocity;
            Vector3 com = part.CenterOfMass;
            var line = new StringBuilder();
            line.Append($"state {beat} {name} {local} body {(body ? 1 : 0)} welded {(IsWelded(part) ? 1 : 0)}");
            line.Append($" pos {F(position.X)} {F(position.Y)} {F(position.Z)}");
            line.Append($" rot {F(orientation.X)} {F(orientation.Y)} {F(orientation.Z)} {F(orientation.W)}");
            line.Append($" vel {F(velocity.X)} {F(velocity.Y)} {F(velocity.Z)} ang {F(spin.X)} {F(spin.Y)} {F(spin.Z)}");
            line.Append($" mass {F(part.Mass)} bodymass {F(BodyMassOf(part))}");
            line.Append($" com {F(com.X)} {F(com.Y)} {F(com.Z)}");
            beats[beat].Add(line.ToString());
        }

        void Counts(int beat, string name, Run run)
        {
            PhysicsCapacityStats stats = run.Capacity;
            beats[beat].Add($"counts {beat} {name} bodies {stats.LiveBodyCount} shapes {stats.LiveShapeCount}");
        }

        // The mass bits the cook left on the actor (JoltPrim.cs 369-424) and
        // the volume of the shape it cooked (GetShapeVolume,
        // JoltPhysicsBackend.cs 2693-2701): OwnVolume weighs the real mesh
        // volume for a cells part (1320), and the shape's own volume is what
        // a cell-volume sum would have used instead.
        string MassLine(uint local, PhysicsActor part)
        {
            IPhysicsBackend backend = backendRef[0] ?? throw new InvalidOperationException("no backend");
            ShapeId shape = (ShapeId)Member(part, "_shape");
            return $"mass {local} hulls {Member(part, "HullCount")} volume {D((double)Member(part, "_massVolume"))} factor {F((float)Member(part, "_massFactor"))} shapevol {F(backend.GetShapeVolume(shape))} kind {Member(part, "_shapeKind")}";
        }

        float ShapeDensity(PhysicsActor part)
        {
            IPhysicsBackend backend = backendRef[0] ?? throw new InvalidOperationException("no backend");
            return backend.GetShapeDensity((ShapeId)Member(part, "_shape"));
        }

        var scenario = new Scenario
        {
            Name = "linkset-cells",
            DefaultDuration = _ => CellsHeartbeats / 11f,
            World = _ => (Enumerable.Repeat(25f, 256 * 256).ToArray(), 20f),
            Setup = run =>
            {
                if (run.Mesher == null)
                    throw new InvalidOperationException("the harness scene has no mesher");
                backendRef[0] = (IPhysicsBackend)Member(run.PhysicsScene, "_backend");
                PhysicsActor root = run.AddPart(PrimitiveBaseShape.CreateBox(), CellsSize, CellsRootAt, Quaternion.Identity, true, CellsRoot);
                PrimitiveBaseShape cut = PrimitiveBaseShape.CreateBox();
                cut.ProfileBegin = 9375;
                PhysicsActor child = run.AddPart(cut, CellsChildSize, CellsChildAt, Quaternion.Identity, true, CellsChild, null, CellsChildDensity);
                root.Buoyancy = 1f;
                child.Buoyancy = 1f;
                actors[CellsRoot] = root;
                actors[CellsChild] = child;
                run.Actor = root;
                run.ActorSize = CellsSize;

                // The shape lines carry the material and rotation read back
                // from the actors after their adds, so a replay reads what
                // the harness gave each part (as prim-cells.txt does).
                string ShapeLine(uint local, string kind, PrimitiveBaseShape pbs, PhysicsActor part, Vector3 size)
                {
                    Quaternion held = (Quaternion)Member(part, "Orientation");
                    return $"shape {local} kind {kind} profile {pbs.ProfileCurve} path {pbs.PathCurve} begin {pbs.ProfileBegin} end {pbs.ProfileEnd} hollow {pbs.ProfileHollow} physical 1 buoyancy 1 convex 0 size {F(size.X)} {F(size.Y)} {F(size.Z)} pos {F(part.Position.X)} {F(part.Position.Y)} {F(part.Position.Z)} scale 100 100 density {F((float)Member(part, "Density"))} friction {F((float)Member(part, "Friction"))} restitution {F((float)Member(part, "Restitution"))} gravity {F((float)Member(part, "GravModifier"))} rot {F(held.X)} {F(held.Y)} {F(held.Z)} {F(held.W)} link {local}";
                }
                shapes.Add(ShapeLine(CellsRoot, "box", PrimitiveBaseShape.CreateBox(), root, CellsSize));
                shapes.Add(ShapeLine(CellsChild, "cut-box", cut, child, CellsChildSize));

                // The lone parts: each with its own body, the child's cells a
                // scaled record over the unit compound at two metres, the root's
                // shape density at the cook's default and the child's at 0, and
                // the counts before any weld.
                State(0, "lone", CellsRoot, root);
                State(0, "lone", CellsChild, child);
                Counts(0, "lone", run);
                preMass[0] = MassLine(CellsRoot, root);
                preMass[1] = MassLine(CellsChild, child);
                beats[0].Add(preMass[0]);
                beats[0].Add(preMass[1]);
                preDensity[0] = ShapeDensity(root);
                preDensity[1] = ShapeDensity(child);
                // The root is the analytic fast path's one convex hull, which
                // starts at Jolt's default. The child at two metres is a scaled
                // record over the unit cells, and GetShapeDensity
                // (JoltPhysicsBackend.cs 2744-2756) answers 0 for a record that
                // is neither a hull list nor a convex shape: a scaled record
                // takes no density at all. That is what the weld's private
                // re-cook is for (MakeShapePrivate, JoltPrim.cs 389-397) — the
                // density has to land on hulls, so a part that may not share
                // first cooks cells of its own at its own size.
                if (preDensity[0] != CellsJoltShapeDensity)
                    throw new InvalidOperationException($"the root's cooked shape does not start at the default density ({preDensity[0]})");
                if (preDensity[1] != 0f)
                    throw new InvalidOperationException($"the child's scaled record answered {preDensity[1]}, want 0");
                beats[0].Add($"shapedensity 0 {CellsRoot} {F(preDensity[0])}");
                beats[0].Add($"shapedensity 0 {CellsChild} {F(preDensity[1])}");

                // The membership change as its own line: the weld waits for
                // the next Simulate's drain (JoltPrim.cs 2028-2042).
                beats[0].Add($"link 0 {CellsChild} {CellsRoot}");
                child.link(root);
            },
            Input = run =>
            {
                if (run.Heartbeats != 1)
                    return;
                IPhysicsBackend backend = backendRef[0] ?? throw new InvalidOperationException("no backend");
                PhysicsActor root = actors[CellsRoot];
                PhysicsActor child = actors[CellsChild];

                // The weld happened in the first Simulate: the child's body
                // is gone and the root's is one dynamic compound.
                if (!BodyIsValid(root) || IsWelded(root))
                    throw new InvalidOperationException("the root is not the compound's body after the weld");
                if (BodyIsValid(child) || !IsWelded(child))
                    throw new InvalidOperationException("the child still has a body after the weld");
                State(1, "welded", CellsRoot, root);
                State(1, "welded", CellsChild, child);
                Counts(1, "welded", run);

                // The scalar mass: LinksetMass (JoltPrim.cs 1346-1352) is
                // each part's own volume times its own density, and each
                // part's Mass reads its own (MassReadoutTests.cs 99-137:
                // the parts' sum is the linkset's, before and after the
                // weld). The root's BodyMass is that sum exactly, and more
                // than its own mass alone: the cut child's volume entered
                // it, and the sum does not say whether its hole obstructs.
                float rootBody = BodyMassOf(root);
                float sum = root.Mass + child.Mass;
                if (rootBody != sum)
                    throw new InvalidOperationException($"the root's BodyMass {rootBody} is not the parts' sum {sum}");
                if (rootBody <= root.Mass)
                    throw new InvalidOperationException("the weld's mass is not more than the root's own");

                // The re-cook keeps the cook's identity: the same hulls, the
                // same real volume, the same factor and the same cells'
                // volume before and after (MakeShapePrivate, 389-399).
                string postMassRoot = MassLine(CellsRoot, root);
                string postMassChild = MassLine(CellsChild, child);
                if (postMassRoot != preMass[0] || postMassChild != preMass[1])
                    throw new InvalidOperationException($"the weld changed the cook's identity: {preMass[0]} / {preMass[1]} became {postMassRoot} / {postMassChild}");
                beats[1].Add(postMassRoot);
                beats[1].Add(postMassChild);

                // The weld's density on the cells: the pin's own formula at
                // 2125 with the pin's own fields — JoltShapeDensity times
                // the child's physical density over the root's times the
                // child's _massFactor. The root's own density is unchanged.
                float pdRoot = (float)Member(root, "PhysicalDensity");
                float pdChild = (float)Member(child, "PhysicalDensity");
                float factor = (float)Member(child, "_massFactor");
                float expected = CellsJoltShapeDensity * pdChild / pdRoot * factor;
                float postRoot = ShapeDensity(root);
                float postChild = ShapeDensity(child);
                if (postRoot != preDensity[0])
                    throw new InvalidOperationException($"the root's shape density moved at the weld ({preDensity[0]} to {postRoot})");
                if (postChild != expected)
                    throw new InvalidOperationException($"the child's cell density {postChild} is not the pin's formula's {expected}");
                if (postChild == preDensity[1])
                    throw new InvalidOperationException("the weld wrote no density onto the child's cells");
                beats[1].Add($"shapedensity 1 {CellsRoot} {F(postRoot)}");
                beats[1].Add($"shapedensity 1 {CellsChild} {F(postChild)}");

                // The rays on the recorded filter, terrain out.
                var filter = QueryFilter.Static | QueryFilter.Dynamic;
                for (int i = 0; i < rays.Count; i++)
                {
                    (string Name, Vector3 Origin, Vector3 Direction, float Length) ray = rays[i];
                    var hits = new RayHit[CellsRaySpan];
                    var start = new System.Numerics.Vector3(ray.Origin.X, ray.Origin.Y, ray.Origin.Z);
                    var direction = new System.Numerics.Vector3(ray.Direction.X, ray.Direction.Y, ray.Direction.Z);
                    int n = backend.RayCastAll(start, direction, ray.Length, filter, hits);
                    if (n >= CellsRaySpan)
                        throw new InvalidOperationException("ray " + ray.Name + " reached its span; the recording would be truncated");
                    var lines = new List<string> { $"ray {ray.Name} origin {F(ray.Origin.X)} {F(ray.Origin.Y)} {F(ray.Origin.Z)} dir {F(ray.Direction.X)} {F(ray.Direction.Y)} {F(ray.Direction.Z)} len {F(ray.Length)}", $"span {CellsRaySpan} {n}" };
                    for (int k = 0; k < n; k++)
                    {
                        RayHit hit = hits[k];
                        lines.Add($"hit {hit.Body.Value} {hit.UserData} {hit.ChildUserData} {F(hit.Distance)} {F(hit.Point.X)} {F(hit.Point.Y)} {F(hit.Point.Z)} {F(hit.Normal.X)} {F(hit.Normal.Y)} {F(hit.Normal.Z)}");
                    }
                    RequireCellsRay(ray.Name, n, hits);
                    rayLines[i] = lines.ToArray();
                }
            },
        };
        Harness.Run(scenario, new HarnessOptions { RateHz = 11, PhysicsRateHz = 0, Duration = CellsHeartbeats / 11f, WarmUpStep = false });

        var text = new StringBuilder("format 1\n");
        text.Append("scenario linkset-cells\n");
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("source JoltScene.cs 1150-1183 1217-1310 1395-1535 1884-1951\n");
        text.Append("prim JoltPrim.cs 366-430 531-660 1224-1237 1250-1360 1453-1502 1991-2056 2061-2131\n");
        text.Append("backend JoltPhysicsBackend.cs 1565-1582 1792-1864 2273-2284 2693-2756 4670-4724\n");
        text.Append("test MassReadoutTests.cs 99-137\n");
        text.Append("terrain 41C80000\n");
        text.Append("filter ").Append((uint)(QueryFilter.Static | QueryFilter.Dynamic)).Append('\n');
        text.Append("rate_hz 11\n");
        text.Append("physics_rate_hz 0\n");
        text.Append("heartbeats ").Append(CellsHeartbeats).Append('\n');
        foreach (string shape in shapes)
            text.Append(shape).Append('\n');
        foreach (string line in beats.SelectMany(list => list))
            text.Append(line).Append('\n');
        for (int i = 0; i < rayLines.Length; i++)
        {
            if (rayLines[i] == null)
                throw new InvalidOperationException("ray " + rays[i].Name + " was not cast");
            foreach (string line in rayLines[i])
                text.Append(line).Append('\n');
        }
        return text.ToString().Replace("\r\n", "\n");
    }

    // The row's identity and obstruction rules, on the answers above: the
    // recording throws rather than carrying a linkset that proves nothing.
    static void RequireCellsRay(string name, int n, RayHit[] hits)
    {
        switch (name)
        {
            case "root-top":
                // The root's own sub-shape is compound child zero: the hit
                // names the root as the parent (ResolveChildUserData,
                // JoltPhysicsBackend.cs 2273-2284).
                if (n != 1 || hits[0].UserData != CellsRoot || hits[0].ChildUserData != CellsRoot)
                    throw new InvalidOperationException($"root-top answered {n} hits ({hits[0].UserData}, {hits[0].ChildUserData})");
                break;
            case "child-ne":
                // The child's cells answer the child: the struck part is the
                // compound child's user data, not the body's.
                if (n != 1 || hits[0].UserData != CellsRoot || hits[0].ChildUserData != CellsChild)
                    throw new InvalidOperationException($"child-ne answered {n} hits ({hits[0].UserData}, {hits[0].ChildUserData})");
                break;
            case "child-notch":
            case "gap":
                // The cut hole stays open inside the compound, and the gap
                // between the parts is empty: a single outer hull over the
                // cells would fill the notch and hit.
                if (n != 0)
                    throw new InvalidOperationException($"ray {name} hit {n} times; the hole must stay open inside the compound");
                break;
            case "side":
                // One query across both parts: the root's west face first,
                // then the child's cells, each naming the part it struck and
                // the distances increasing. A convex shape answers its entry
                // only — the backend's RayCastSettings default ignores back
                // faces — so the count is the root's one face plus however
                // many cells the line crosses.
                if (n < 2)
                    throw new InvalidOperationException($"side answered {n} hits");
                if (hits[0].UserData != CellsRoot || hits[0].ChildUserData != CellsRoot)
                    throw new InvalidOperationException($"side's first hit names {hits[0].ChildUserData}, want the root");
                for (int k = 1; k < n; k++)
                {
                    if (hits[k].UserData != CellsRoot || hits[k].ChildUserData != CellsChild)
                        throw new InvalidOperationException($"side hit {k} names {hits[k].ChildUserData}, want the child");
                    if (hits[k].Distance <= hits[k - 1].Distance)
                        throw new InvalidOperationException("side hits are not in increasing distance order");
                }
                break;
            default:
                throw new InvalidOperationException("unknown ray " + name);
        }
    }
}