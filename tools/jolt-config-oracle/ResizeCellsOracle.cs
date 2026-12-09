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
// Two cases, each its own harness run at the rate-0 heartbeat (one step per
// heartbeat, `Harness.cs` 1861) on flat terrain:
//   lone - a hollow box (ProfileHollow 25000), physical with buoyancy 1 so it
//          holds its place, resting on the terrain. Its Size goes from
//          1 x 1 x 1 to 1 x 1 x 0.5, which lifts its bottom off the ground,
//          and then its Shape to a cut box (ProfileBegin 9375).
//   link - the same hollow box welded as a child of a plain box root, both
//          resting on the terrain. The child's Size changes, so the root's
//          compound is rebuilt and the root's body is replaced.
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
// ground. Two reads must match. It writes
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
        return text.ToString().Replace("\r\n", "\n");
    }

    /// <summary>One case: the parts it places, the changes it makes and every
    /// observation it reads back. The two cases differ only in the link.</summary>
    static string CaptureResizeCellsCase(string name)
    {
        bool linked = name == "link";
        uint hollowLocal = linked ? ResizeCellsLinkedHollowLocal : ResizeCellsLoneLocal;
        Vector3 at = linked
            ? new Vector3(98.5f, 160.5f, Course.Ground + 0.5f)
            : new Vector3(64.5f, 160.5f, Course.Ground + 0.5f);
        var lines = new List<string>();
        // The shape the part is placed with and the size it is changed to: the
        // `resize` line reads the shape back after the size change and the
        // `reshape` line after the shape change, so both are kept here.
        PrimitiveBaseShape hollowShape = PrimitiveBaseShape.CreateBox();
        hollowShape.ProfileHollow = 25000;
        var rays = ResizeCellsRays(at);
        PhysicsActor hollow = null;
        PhysicsActor root = null;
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
            State(phase, hollow, "hollow", !linked);
            if (root != null)
                State(phase, root, "root", true);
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
                if (linked)
                {
                    root = run.AddPart(PrimitiveBaseShape.CreateBox(), one, new Vector3(96.5f, 160.5f, Course.Ground + 0.5f), rotation, true, ResizeCellsRootLocal);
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
                // The root's line first: it is the part the harness added first,
                // and the order the fixture carries is the order a replay places
                // them in, which the weld needs the root to exist already.
                if (root != null)
                {
                    lines.Add(
                        PartLine(name, "root", ResizeCellsRootLocal, PrimitiveBaseShape.CreateBox(), root));
                }
                lines.Add(PartLine(name, "hollow", hollowLocal, hollowShape, hollow));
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

    static bool linked(string name) => name == "link";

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