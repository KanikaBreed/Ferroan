// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// Q137 (P3.41b): a size change and a shape change on a hollow prim whose cells
// rebuild. `JoltPrim.Size` (1141-1153) rejects a non-finite size, assigns and
// calls `Rebuild`, then `CheckComplexity` when physical; `JoltPrim.Shape`
// (1155-1164) assigns and rebuilds. `Rebuild` (960-984) keeps the body of a
// part that is neither a welded child nor a compound root: it cooks the new
// shape, swaps it on with `SetBodyShape(..., recomputeMass: false)` so the body
// stays at its current transform, writes the mass the new shape gives a
// physical part (`SetLoneBodyMass` 1326-1332, whose `OwnVolume` 1320 weighs the
// cells' real volume), and releases the old handle. `RecookLinkedShape`
// (494-509) is the welded and compound-root branch: the part's own shape is
// re-cooked, the old handle released - the compound holds its own reference
// until the rebuild releases it - and the root is marked, so
// `RebuildCompoundNow` (2070-2142) replaces the root's body at the top of the
// next simulate. A body whose shape changed has its old manifolds dropped, so
// what the old geometry was touching is no longer reported: the collision watch
// is the witness for "old collisions disappear".
//
// Three cases, each its own harness run at the rate-0 heartbeat (one step per
// heartbeat, `Harness.cs` 1861) on flat terrain:
//   lone - a hollow box (ProfileHollow 25000), physical with buoyancy 1 so it
//          holds its place, resting on the terrain. Its Size goes from
//          1 x 1 x 1 to 1 x 1 x 0.5, which lifts its bottom off the ground,
//          and then its Shape to a cut box (ProfileBegin 9375).
//   link - the same hollow box welded as a child of a plain box root, both
//          resting on the terrain. The child's Size changes, so the root's
//          compound is rebuilt and the root's body is replaced.
//   linkroot - a plain box root with the same hollow box welded as each of two
//          children, all three resting on the terrain. The *root's* Size and
//          then its Shape change: `Rebuild` (962-984) sends a compound root to
//          `RecookLinkedShape` (494-509) exactly as it sends a welded child, so
//          the root's own shape is re-cooked and the root is marked, and
//          `RebuildCompoundNow` (2070-2142) replaces the root's body with one
//          compound of the root and *every* part it holds. The second child is
//          never edited and is the witness that the rebuild carries it: a ray
//          down its wall names it as its struck child at all four phases.
// Every observation is read back from the actor and the backend, never computed
// here: the body handle, the motion type from the backend's own body record, the
// InWorldz size hold, `_shapeKind`, `HullCount`, `_massVolume`, `_massFactor`,
// `PhysicsCost` and `Mass` (JoltPrim.cs 264-277, 369-427, 1313-1343). The
// backend's live body and shape counts are not recorded: the shape count is not
// monotone under a weld (3, 4, 5, 5 over the link case's four phases), so it is
// no witness of the released old shape, and the scene holds no counter to
// compare it with. The removal is the handles, which both sides record. Each
// change is written as its own `part` line
// (`hollow` as placed, `resize` after the size, `reshape` after the shape), read
// back from the actor after the change, so a replay re-cooks from the input the
// harness gave and not from a literal of its own. Four rays per phase on the Static | Dynamic
// filter, as the `prim-cells` recording casts them: one from the side at the
// part's centre height, one down the middle, one down 0.4 m east of the middle
// and one down the notch `ProfileBegin` 9375 removes. The terrain stays out of
// that filter, so a ray down an open hole misses instead of answering on the
// ground. `linkroot` casts its four around the root instead, because the root is
// the part that changes there: a shorter side ray across the root and its west
// child, the middle and the notch of the root's own cells, and one down the east
// child's wall, the part that is never edited. Two reads must match. It writes
// fixtures/jolt-record/resize-cells.txt. The pinned checkout is not modified.

using System.Globalization;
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
    /// <summary>The heartbeats one case runs. The setup is read before the
    /// first step, the resting witness after one, and each change after the
    /// step that follows it.</summary>
    const int ResizeCellsBeats = 4;
    const float ResizeCellsRaySpan = 30f;
    const float ResizeCellsCeiling = 50f;
    const uint ResizeCellsLoneLocal = 7601u;
    const uint ResizeCellsLinkedHollowLocal = 7602u;
    const uint ResizeCellsRootLocal = 7603u;
    // The third case's linkset: the root whose own Size and Shape change, and
    // the two children it holds, of which the east one is never edited.
    const uint ResizeCellsThreeRootLocal = 7604u;
    const uint ResizeCellsThreeWestLocal = 7605u;
    const uint ResizeCellsThreeEastLocal = 7606u;

    static string ResizeCellsText()
    {
        string first = CaptureResizeCells();
        string second = CaptureResizeCells();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("resize-cells recording differed between two reads");
        return first;
    }

    static string CaptureResizeCells()
    {
        var text = new StringBuilder("format 1\n");
        text.Append("channel harness\n");
        text.Append("scenario resize-cells\n");
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("source_size JoltPrim.cs 1141-1153\n");
        text.Append("source_shape JoltPrim.cs 1155-1164\n");
        text.Append("source_rebuild JoltPrim.cs 960-984\n");
        text.Append("source_linked JoltPrim.cs 494-509\n");
        text.Append("source_compound JoltPrim.cs 2070-2142\n");
        text.Append("source_mass JoltPrim.cs 1313-1343\n");
        text.Append("source_count JoltPrim.cs 264-277\n");
        text.Append("source_cells JoltScene.cs 1885-1951\n");
        text.Append("source_guard NonFiniteGuard.cs 53\n");
        text.Append("rate_hz 11\n");
        text.Append("physics_rate_hz 0\n");
        text.Append("reads 2\n");
        text.Append("heartbeat ").Append(F(1f / 11f)).Append('\n');
        text.Append("beats ").Append(ResizeCellsBeats.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("terrain ").Append(F(Course.Ground)).Append('\n');
        // Static | Dynamic: the parts are dynamic bodies and the terrain stays
        // out of the filter, so a ray down an open hole misses.
        text.Append("filter ").Append((uint)(QueryFilter.Static | QueryFilter.Dynamic)).Append('\n');
        text.Append("ray_span 3\n");
        text.Append('\n');
        text.Append(CaptureResizeCellsCase("lone"));
        text.Append('\n');
        text.Append(CaptureResizeCellsCase("link"));
        text.Append('\n');
        text.Append(CaptureResizeCellsCase("linkroot"));
        return text.ToString().Replace("\r\n", "\n");
    }

    /// <summary>One case: the parts it places, the changes it makes and every
    /// observation it reads back. The three cases differ in the link and in which
    /// part changes: `lone` changes the part it holds, `link` changes a welded
    /// child, and `linkroot` changes the compound root itself.</summary>
    static string CaptureResizeCellsCase(string name)
    {
        bool linked = name == "link" || name == "linkroot";
        // The third case edits the root of a three-part linkset. `Rebuild`
        // (962-984) sends a compound root to `RecookLinkedShape` (494-509)
        // exactly as it sends a welded child, so the root's own shape is
        // re-cooked and the root is marked, and `RebuildCompoundNow`
        // (2070-2142) replaces its body with one compound of the root and
        // every part it holds. The edited part is `hollow` in all three cases;
        // in this one it is the root, and the two children are plain boxes that
        // are never edited.
        bool rootEdited = name == "linkroot";
        uint hollowLocal = name switch
        {
            "lone" => ResizeCellsLoneLocal,
            "link" => ResizeCellsLinkedHollowLocal,
            _ => ResizeCellsThreeRootLocal,
        };
        uint rootLocal = ResizeCellsRootLocal;
        Vector3 at = name switch
        {
            "lone" => new Vector3(64.5f, 160.5f, Course.Ground + 0.5f),
            "link" => new Vector3(98.5f, 160.5f, Course.Ground + 0.5f),
            _ => new Vector3(128.5f, 160.5f, Course.Ground + 0.5f),
        };
        Vector3 rootAt = new Vector3(96.5f, 160.5f, Course.Ground + 0.5f);
        Vector3 westAt = new Vector3(130.5f, 160.5f, Course.Ground + 0.5f);
        Vector3 eastAt = new Vector3(132.5f, 160.5f, Course.Ground + 0.5f);
        var lines = new List<string>();
        // The shape the part is placed with and the size it is changed to: the
        // `resize` line reads the shape back after the size change and the
        // `reshape` line after the shape change, so both are kept here.
        PrimitiveBaseShape hollowShape = PrimitiveBaseShape.CreateBox();
        hollowShape.ProfileHollow = 25000;
        PrimitiveBaseShape plainShape = PrimitiveBaseShape.CreateBox();
        var rays = rootEdited ? ResizeCellsThreeRays(at, eastAt) : ResizeCellsRays(at);
        PhysicsActor hollow = null;
        PhysicsActor root = null;
        PhysicsActor west = null;
        PhysicsActor east = null;
        PhysicsActor watched = null;
        IPhysicsBackend backend = null;
        var watch = new CollisionWatch(name);

        // `motion` is the backend's own body record, so it needs a body of its
        // own: a welded child has none, and its root carries the motion.
        void State(string phase, PhysicsActor actor, string which, bool motion)
        {
            if (actor == null)
                throw new InvalidOperationException(name + ": " + which + " was not created");
            Vector3 size = actor.Size;
            Vector3 position = actor.Position;
            Vector3 velocity = actor.Velocity;
            lines.Add(
                "state " + name + " " + phase + " " + which
                + " handle " + ToggleHandle(actor).ToString(CultureInfo.InvariantCulture)
                + (motion ? " motion " + ResizeMotion(actor) : "")
                + " held " + OnOff((bool)Member(actor, "_sizeHeld"))
                + " physical " + OnOff(actor.IsPhysical)
                + " size " + F(size.X) + " " + F(size.Y) + " " + F(size.Z)
                + " pos " + F(position.X) + " " + F(position.Y) + " " + F(position.Z)
                + " vel " + F(velocity.X) + " " + F(velocity.Y) + " " + F(velocity.Z));
            // `kind` is last and is not whitespace-delimited: a cells cook labels
            // itself "hulls(prim x4)", and the `prim-cells` recording puts its
            // label last for the same reason.
            lines.Add(
                "cook " + name + " " + phase + " " + which
                + " hulls " + Convert.ToUInt32(Member(actor, "HullCount"), CultureInfo.InvariantCulture).ToString(CultureInfo.InvariantCulture)
                + " volume " + D((double)Member(actor, "_massVolume"))
                + " factor " + F((float)Member(actor, "_massFactor"))
                + " cost " + F(actor.PhysicsCost)
                + " mass " + F(actor.Mass)
                + " kind " + Member(actor, "_shapeKind"));
        }

        void Touch(string phase)
        {
            var touching = new SortedSet<uint>();
            bool land = false;
            foreach (var entry in watch.Log)
            {
                switch (entry.Item2)
                {
                    case "start": touching.Add(entry.Item3); break;
                    case "end": touching.Remove(entry.Item3); break;
                    case "land start": land = true; break;
                    case "land end": land = false; break;
                    // An update names a count, not a collider; it carries no
                    // change to the set. The full log is written at the end.
                    case "update": break;
                    default: throw new InvalidOperationException("unknown watch event " + entry.Item2);
                }
            }
            lines.Add(
                "touch " + name + " " + phase
                + " land " + (land ? "1" : "0")
                + " ids " + (touching.Count == 0 ? "none" : string.Join(",", touching)));
        }

        void Cast(string phase)
        {
            var filter = QueryFilter.Static | QueryFilter.Dynamic;
            for (int i = 0; i < rays.Count; i++)
            {
                (string RayName, Vector3 Origin, Vector3 Direction, float Length) ray = rays[i];
                lines.Add(
                    "ray " + name + " " + phase + " " + ray.RayName
                    + " origin " + F(ray.Origin.X) + " " + F(ray.Origin.Y) + " " + F(ray.Origin.Z)
                    + " dir " + F(ray.Direction.X) + " " + F(ray.Direction.Y) + " " + F(ray.Direction.Z)
                    + " len " + F(ray.Length));
                var start = new System.Numerics.Vector3(ray.Origin.X, ray.Origin.Y, ray.Origin.Z);
                var direction = new System.Numerics.Vector3(ray.Direction.X, ray.Direction.Y, ray.Direction.Z);
                RayHit[] hits = new RayHit[3];
                int n = backend.RayCastAll(start, direction, ray.Length, filter, hits);
                if (n > hits.Length)
                    throw new InvalidOperationException("ray " + ray.RayName + " answered past its span");
                lines.Add("span " + name + " " + phase + " " + ray.RayName + " 3 " + n.ToString(CultureInfo.InvariantCulture));
                for (int k = 0; k < n; k++)
                {
                    RayHit hit = hits[k];
                    lines.Add(
                        "hit " + name + " " + phase + " " + ray.RayName
                        + " " + hit.Body.Value.ToString(CultureInfo.InvariantCulture)
                        + " " + hit.UserData.ToString(CultureInfo.InvariantCulture)
                        + " " + hit.ChildUserData.ToString(CultureInfo.InvariantCulture)
                        + " " + F(hit.Distance)
                        + " " + F(hit.Point.X) + " " + F(hit.Point.Y) + " " + F(hit.Point.Z)
                        + " " + F(hit.Normal.X) + " " + F(hit.Normal.Y) + " " + F(hit.Normal.Z));
                }
            }
        }

        void Phase(string phase)
        {
            if (rootEdited)
            {
                // The edited part is the compound root, so it carries the motion,
                // and both children are welded and have no body of their own.
                // Their lines are the witness that the compound the root's
                // rebuilds make carries every part it holds.
                State(phase, root, "root", true);
                State(phase, west, "west", false);
                State(phase, east, "east", false);
            }
            else
            {
                State(phase, hollow, "hollow", !linked);
                if (root != null)
                    State(phase, root, "root", true);
            }
            Touch(phase);
            Cast(phase);
        }

        var scenario = new Scenario
        {
            Name = "resize-cells-" + name,
            DefaultDuration = _ => ResizeCellsBeats / 11f,
            World = _ => (Enumerable.Repeat(Course.Ground, Course.Size * Course.Size).ToArray(), Course.Water),
            Setup = run =>
            {
                if (run.Mesher == null)
                    throw new InvalidOperationException("the harness scene has no mesher");
                backend = (IPhysicsBackend)Member(run.PhysicsScene, "_backend");
                var one = new Vector3(1f);
                Quaternion rotation = Quaternion.Identity;
                if (rootEdited)
                {
                    // The root is the hollow part this case edits, and the two
                    // children are plain boxes that are never touched. The root
                    // is added first, because the weld needs it to exist.
                    hollow = run.AddPart(hollowShape, one, at, rotation, true, hollowLocal);
                    hollow.Buoyancy = 1f;
                    root = hollow;
                    west = run.AddPart(plainShape, one, westAt, rotation, true, ResizeCellsThreeWestLocal, root);
                    west.Buoyancy = 1f;
                    east = run.AddPart(plainShape, one, eastAt, rotation, true, ResizeCellsThreeEastLocal, root);
                    east.Buoyancy = 1f;
                    watched = root;
                }
                else if (linked)
                {
                    root = run.AddPart(plainShape, one, rootAt, rotation, true, rootLocal);
                    root.Buoyancy = 1f;
                    hollow = run.AddPart(hollowShape, one, at, rotation, true, hollowLocal, root);
                    hollow.Buoyancy = 1f;
                    watched = root;
                }
                else
                {
                    hollow = run.AddPart(hollowShape, one, at, rotation, true, hollowLocal);
                    hollow.Buoyancy = 1f;
                    watched = hollow;
                }
                run.Watches.Add(watch);
                watch.Attach(watched, run);
                run.Actor = hollow;
                run.ActorSize = one;
                // The lines are in the order the harness added the parts: the
                // root first, because the weld needs the root to exist already,
                // and a replay places them in the order the fixture carries.
                if (rootEdited)
                {
                    lines.Add(PartLine(name, "root", hollowLocal, hollowShape, hollow));
                    lines.Add(PartLine(name, "west", ResizeCellsThreeWestLocal, plainShape, west));
                    lines.Add(PartLine(name, "east", ResizeCellsThreeEastLocal, plainShape, east));
                }
                else
                {
                    if (root != null)
                    {
                        lines.Add(PartLine(name, "root", rootLocal, plainShape, root));
                    }
                    lines.Add(PartLine(name, "hollow", hollowLocal, hollowShape, hollow));
                }
                Phase("placed");
            },
            Input = run =>
            {
                if (run.Heartbeats == 1)
                {
                    // One step has run, so the part has rested on the terrain
                    // and the watch holds whatever that step reported. Then the
                    // size change, which lifts its bottom off the ground.
                    Phase("resting");
                    hollow.Size = new Vector3(1f, 1f, 0.5f);
                    // The input a replay re-cooks from, read back from the actor
                    // after the change rather than written here again.
                    lines.Add(PartLine(name, "resize", hollowLocal, hollowShape, hollow));
                }
                else if (run.Heartbeats == 2)
                {
                    Phase("shrunk");
                    PrimitiveBaseShape cut = PrimitiveBaseShape.CreateBox();
                    cut.ProfileBegin = 9375;
                    hollow.Shape = cut;
                    lines.Add(PartLine(name, "reshape", hollowLocal, cut, hollow));
                }
                else if (run.Heartbeats == 3)
                {
                    Phase("notched");
                }
            },
        };
        RunResult result = Harness.Run(scenario, new HarnessOptions
        {
            RateHz = 11.0,
            PhysicsRateHz = 0.0,
            Duration = ResizeCellsBeats / 11f,
            WarmUpStep = false,
        });
        if (result.PhysicsRateHz != 0)
            throw new InvalidOperationException(name + ": the physics rate was not 0");
        // The watch ran for the whole case, so its log is the case's collision
        // record: every start, end and update with its time.
        foreach (var entry in watch.Log)
        {
            lines.Add(
                "watch " + name + " local " + watched.LocalID.ToString(CultureInfo.InvariantCulture)
                + " t " + F((float)entry.Item1) + " " + entry.Item2 + " "
                + entry.Item3.ToString(CultureInfo.InvariantCulture));
        }
        RequireResizeCells(name, lines);
        return string.Join("\n", lines) + "\n";
    }

    /// <summary>One placed part and the material and rotation its actor holds
    /// after the add, read back from it (`JoltPrim.cs` 1292, 1382, 1392, 1436;
    /// the `Orientation` property at 1066), so a replay reads what the harness
    /// gave each part and not literals of its own.</summary>
    static string PartLine(string name, string which, uint local, PrimitiveBaseShape shape, PhysicsActor actor)
    {
        Quaternion held = (Quaternion)Member(actor, "Orientation");
        return "part " + name + " " + which + " local " + local.ToString(CultureInfo.InvariantCulture)
            + " profile " + shape.ProfileCurve + " path " + shape.PathCurve
            + " begin " + shape.ProfileBegin + " end " + shape.ProfileEnd
            + " hollow " + shape.ProfileHollow + " physical 1 buoyancy 1 convex 0"
            + " scale " + shape.PathScaleX.ToString(CultureInfo.InvariantCulture)
            + " " + shape.PathScaleY.ToString(CultureInfo.InvariantCulture)
            + " size " + F(actor.Size.X) + " " + F(actor.Size.Y) + " " + F(actor.Size.Z)
            + " pos " + F(actor.Position.X) + " " + F(actor.Position.Y) + " " + F(actor.Position.Z)
            + " density " + F((float)Member(actor, "Density"))
            + " friction " + F((float)Member(actor, "Friction"))
            + " restitution " + F((float)Member(actor, "Restitution"))
            + " gravity " + F((float)Member(actor, "GravModifier"))
            + " rot " + F(held.X) + " " + F(held.Y) + " " + F(held.Z) + " " + F(held.W);
    }

    /// <summary>The four rays one case casts, around its hollow part.</summary>
    static List<(string RayName, Vector3 Origin, Vector3 Direction, float Length)> ResizeCellsRays(Vector3 at)
        => new()
        {
            ("side", new Vector3(at.X - 4f, at.Y, at.Z), new Vector3(1f, 0f, 0f), 8f),
            ("middle", new Vector3(at.X, at.Y, ResizeCellsCeiling), new Vector3(0f, 0f, -1f), ResizeCellsRaySpan),
            ("wall", new Vector3(at.X + 0.4f, at.Y, ResizeCellsCeiling), new Vector3(0f, 0f, -1f), ResizeCellsRaySpan),
            ("notch", new Vector3(at.X - 0.1f, at.Y - 0.35f, ResizeCellsCeiling), new Vector3(0f, 0f, -1f), ResizeCellsRaySpan),
        };

    /// <summary>The four rays the three-part case casts, all around the root,
    /// which is the part that changes. The side ray is shorter than the other
    /// cases' because its span is three hits: the hollow root answers two of them
    /// and the west child one, and the east child is beyond it. `middle` runs
    /// down the root's open hollow middle and `notch` down the wedge
    /// `ProfileBegin` 9375 removes from its cells, so together they say the root's
    /// own shape was replaced and not a child's. `sibling` runs down the east
    /// child's wall, a part that is never edited, and is the witness that the
    /// compound the root's rebuilds make carries it.</summary>
    static List<(string RayName, Vector3 Origin, Vector3 Direction, float Length)> ResizeCellsThreeRays(
        Vector3 root, Vector3 east)
        => new()
        {
            ("side", new Vector3(root.X - 4f, root.Y, root.Z), new Vector3(1f, 0f, 0f), 7f),
            ("middle", new Vector3(root.X, root.Y, ResizeCellsCeiling), new Vector3(0f, 0f, -1f), ResizeCellsRaySpan),
            ("notch", new Vector3(root.X - 0.1f, root.Y - 0.35f, ResizeCellsCeiling), new Vector3(0f, 0f, -1f), ResizeCellsRaySpan),
            ("sibling", new Vector3(east.X + 0.4f, east.Y, ResizeCellsCeiling), new Vector3(0f, 0f, -1f), ResizeCellsRaySpan),
        };

    /// <summary>The three words a `size` triple carries, as the recording wrote
    /// them. `Token` takes one word and a size is three.</summary>
    static string SizeTriple(string line)
    {
        int at = line.IndexOf(" size ", StringComparison.Ordinal);
        int end = line.IndexOf(" pos ", StringComparison.Ordinal);
        if (at < 0 || end < 0 || end <= at)
            throw new InvalidOperationException("size missing");
        return line[(at + " size ".Length)..end];
    }

    /// <summary>The recording must carry what the row closes on, or the run
    /// fails instead of writing a degenerate fixture.</summary>
    static void RequireResizeCells(string name, List<string> lines)
    {
        string Line(string prefix)
        {
            foreach (string line in lines)
            {
                if (line.StartsWith(prefix, StringComparison.Ordinal))
                    return line;
            }
            throw new InvalidOperationException(name + ": missing a line for " + prefix);
        }
        string[] Phases = { "placed", "resting", "shrunk", "notched" };
        if (three(name))
        {
            // The compound root is the part that changes. `Rebuild` (962-984)
            // sends it to `RecookLinkedShape` (494-509) exactly as it sends a
            // welded child, so its own shape is re-cooked, its old handle
            // released and the root marked, and `RebuildCompoundNow`
            // (2070-2142) replaces its body at the top of the next simulate with
            // one compound of the root and every part it holds. Four phases and
            // two changes give four different root handles: the unwelded body
            // before the first simulate and then one per rebuild.
            string previous = null;
            foreach (string phase in Phases)
            {
                string handle = Token(Line("state " + name + " " + phase + " root "), "handle");
                if (previous != null && handle == previous)
                    throw new InvalidOperationException(name + ": the compound was not rebuilt at " + phase);
                previous = handle;
            }
            // The root's own shape is the one that changed: its size reads back
            // halved in Z from `shrunk` on, its weight follows the size while its
            // hull count does not, and the cut box replaces the cells.
            foreach (string phase in new[] { "shrunk", "notched" })
            {
                if (SizeTriple(Line("state " + name + " " + phase + " root ")) != "3F800000 3F800000 3F000000")
                    throw new InvalidOperationException(name + ": the root's size did not take at " + phase);
            }
            string rootCookPlaced = Line("cook " + name + " placed root ");
            string rootCookShrunk = Line("cook " + name + " shrunk root ");
            string rootCookNotched = Line("cook " + name + " notched root ");
            if (ResizeCellsVolume(Token(rootCookShrunk, "volume")) >= ResizeCellsVolume(Token(rootCookPlaced, "volume")))
                throw new InvalidOperationException(name + ": a smaller root did not weigh less");
            if (Token(rootCookPlaced, "hulls") != Token(rootCookShrunk, "hulls"))
                throw new InvalidOperationException(
                    name + ": the root's size change moved its hull count\n  " + rootCookPlaced
                    + "\n  " + rootCookShrunk);
            if (Token(rootCookPlaced, "hulls") == Token(rootCookNotched, "hulls")
                || ResizeCellsKind(rootCookPlaced) == ResizeCellsKind(rootCookNotched))
                throw new InvalidOperationException(
                    name + ": the root's own shape was not re-cooked\n  " + rootCookPlaced
                    + "\n  " + rootCookNotched);
            // The two children are never edited and stay where they were, with
            // the size they were placed with: a rebuild of the root's compound
            // carries them and does not touch them.
            foreach (string which in new[] { "west", "east" })
            {
                foreach (string phase in Phases)
                {
                    string line = Line("state " + name + " " + phase + " " + which + " ");
                    if (SizeTriple(line) != "3F800000 3F800000 3F800000")
                        throw new InvalidOperationException(name + ": " + which + " changed size at " + phase);
                }
            }
            // The east child is the witness that the rebuilt compound carries it.
            // Before the first simulate it is a body of its own and no hit names
            // a struck child; from `resting` every hit on the compound names the
            // root as its body and the east child as its struck child.
            foreach (string phase in Phases)
            {
                string span = Line("span " + name + " " + phase + " sibling ");
                if (Token(span, "3") != "1")
                    throw new InvalidOperationException(
                        name + ": the untouched east child left the compound at " + phase + "\n  " + span);
                string[] hit = Line("hit " + name + " " + phase + " sibling ").Split(' ');
                string struck = phase == "placed" ? "0" : ResizeCellsThreeEastLocal.ToString(CultureInfo.InvariantCulture);
                if (hit[6] != struck)
                    throw new InvalidOperationException(
                        name + ": the sibling ray named " + hit[6] + " instead of " + struck + " at " + phase);
            }
            // The root's own cells: its open hollow middle stays open through the
            // size change and closes when the shape becomes the cut box, and the
            // wedge `ProfileBegin` 9375 removes is over it in the other three
            // phases and gone in the last. Both are the root's, not a child's.
            foreach (string phase in new[] { "placed", "resting", "shrunk" })
            {
                if (Token(Line("span " + name + " " + phase + " middle "), "3") != "0")
                    throw new InvalidOperationException(name + ": the root's hollow middle closed at " + phase);
                if (Token(Line("span " + name + " " + phase + " notch "), "3") != "1")
                    throw new InvalidOperationException(name + ": the root's notch missed before the cut at " + phase);
            }
            if (Token(Line("span " + name + " notched middle "), "3") != "1")
                throw new InvalidOperationException(name + ": the cut box's middle stayed open");
            if (Token(Line("span " + name + " notched notch "), "3") != "0")
                throw new InvalidOperationException(name + ": the root's shape change did not cut its own cells");
            // No touch requirement here, and the watch log is empty: the linkset
            // is weightless (buoyancy 1) and rests exactly on the terrain, and
            // the root's resize lifts its bottom off it, so nothing is reported
            // touching in the four beats. The removal is this case's witness
            // instead, as it is the link case's: four different root handles, one
            // per phase, which is `RecookLinkedShape` marking the root and
            // `RebuildCompoundNow` replacing its body and taking the old body's
            // manifolds with it.
            return;
        }
        // `Rebuild` keeps the body of a part that is neither a welded child nor
        // a compound root, so every phase of the lone case reads one handle. A
        // welded child has no body of its own, so the link case reads its
        // root's further down: that is the removal this channel names exact.
        if (!linked(name))
        {
            string placed = Line("state " + name + " placed hollow ");
            string resting = Line("state " + name + " resting hollow ");
            string shrunk = Line("state " + name + " shrunk hollow ");
            string notched = Line("state " + name + " notched hollow ");
            if (Token(placed, "handle") != Token(resting, "handle")
                || Token(resting, "handle") != Token(shrunk, "handle")
                || Token(shrunk, "handle") != Token(notched, "handle"))
            {
                throw new InvalidOperationException(name + ": the lone part's body was replaced");
            }
        }
        string placedCook = Line("cook " + name + " placed hollow ");
        string shrunkCook = Line("cook " + name + " shrunk hollow ");
        string notchedCook = Line("cook " + name + " notched hollow ");
        // The size change re-cooks the unit shape and scales it, so the cells
        // rebuild and the weight follows the size while the hull count does not
        // move; the shape change replaces the cells, so the count does.
        if (ResizeCellsVolume(Token(shrunkCook, "volume")) >= ResizeCellsVolume(Token(placedCook, "volume")))
            throw new InvalidOperationException(name + ": a smaller part did not weigh less");
        if (Token(placedCook, "hulls") != Token(shrunkCook, "hulls"))
            throw new InvalidOperationException(
                name + ": a size change moved the hull count\n  " + placedCook + "\n  " + shrunkCook);
        if (Token(placedCook, "hulls") == Token(notchedCook, "hulls")
            || ResizeCellsKind(placedCook) == ResizeCellsKind(notchedCook))
            throw new InvalidOperationException(
                name + ": the shape change did not re-cook\n  " + placedCook
                + "\n  " + shrunkCook + "\n  " + notchedCook);
        // The hole stays open on the cells: a ray down a hollow box's middle
        // misses, as the `prim-cells` recording has it. The link case reads it
        // after the first step, because `RebuildCompoundNow` welds the child
        // into its root's compound at the top of that simulate and before it
        // casts anything.
        string middle = Line("span " + name + (linked(name) ? " resting " : " placed ") + "middle ");
        if (Token(middle, "3") != "0")
            throw new InvalidOperationException(name + ": the hollow box's middle ray hit " + middle);
        // Something must be touching for "old collisions disappear" to mean
        // anything. The lone part rests from the first step and the shrink lifts
        // its bottom off the ground, so the watch loses the land: that is the
        // disappearance. A linkset's compound is rebuilt at the top of the first
        // simulate and its new body collides from the second, so the link case
        // reads its touching from the phases after that; its witness is the
        // removal instead — `RecookLinkedShape` marks the root,
        // `RebuildCompoundNow` replaces its body, and the old body's manifolds
        // go with it, which is why the root does not keep its handle.
        string restingTouch = Line("touch " + name + " resting ");
        string shrunkTouch = Line("touch " + name + " shrunk ");
        string notchedTouch = Line("touch " + name + " notched ");
        if (!linked(name))
        {
            if (Token(restingTouch, "ids") == "none" && Token(restingTouch, "land") == "0")
                throw new InvalidOperationException(
                    name + ": nothing was touching after the first step\n  " + restingTouch);
            if (Token(shrunkTouch, "ids") == Token(restingTouch, "ids")
                && Token(shrunkTouch, "land") == Token(restingTouch, "land"))
                throw new InvalidOperationException(name + ": the shrink did not change what the part touches");
            return;
        }
        if (Token(notchedTouch, "ids") == "none" && Token(notchedTouch, "land") == "0")
            throw new InvalidOperationException(
                name + ": the linkset was not touching the ground\n  " + notchedTouch);
        // A welded part marks its root and `RebuildCompoundNow` replaces the
        // root's body, so the resize does not keep the handle it rested with.
        string rootResting = Line("state " + name + " resting root ");
        string rootShrunk = Line("state " + name + " shrunk root ");
        string rootNotched = Line("state " + name + " notched root ");
        if (Token(rootResting, "handle") == Token(rootShrunk, "handle"))
            throw new InvalidOperationException(name + ": the compound was not rebuilt");
        if (Token(rootShrunk, "handle") == Token(rootNotched, "handle"))
            throw new InvalidOperationException(name + ": the shape change did not rebuild the compound again");
    }

    static bool linked(string name) => name is "link" or "linkroot";

    /// <summary>The third case, in which the compound root is the part that
    /// changes and the two children are not.</summary>
    static bool three(string name) => name == "linkroot";

    /// <summary>The `_shapeKind` tail of a `cook` line. The label runs to the
    /// end of the line and holds a space ("hulls(prim x4)"), so it is not a
    /// word like the numbers before it.</summary>
    static string ResizeCellsKind(string line)
    {
        int at = line.IndexOf(" kind ", StringComparison.Ordinal);
        return at < 0 ? string.Empty : line[(at + " kind ".Length)..];
    }

    /// <summary>The `_massVolume` bits as the `double` they are: the real
    /// volume is not a widened `float` (`JoltPrim.cs` 369).</summary>
    static double ResizeCellsVolume(string hex)
        => BitConverter.Int64BitsToDouble((long)ulong.Parse(hex, NumberStyles.HexNumber, CultureInfo.InvariantCulture));
}