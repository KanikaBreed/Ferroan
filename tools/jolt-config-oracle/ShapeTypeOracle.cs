// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// PRIM_PHYSICS_SHAPE_TYPE through the scene setter in a real group (P3.51).
// The value rules are the pinned SceneObjectPart.cs ones and the prim-flags
// fixture pins them at Pin10 (root-none-becomes-prim,
// mesh-root-none-becomes-convex, child-extra-only, extra-out-of-range):
// DefaultPhysicsShapeType (1857-1866) is convex for a mesh part and prim for
// every other, the setter (1929-1976) restores that default for NONE on the
// root, keeps NONE on a child, and an out-of-range value takes the default.
// What this scenario records is the Jolt module's side of those rules at the
// pin's 11 Hz heartbeat on the rate-0 harness and the deterministic
// linux-x64 joltc, in one real group: a physical 2 x 3 x 4 m cut-box root
// (ProfileBegin 9375) of shape type CONVEX and a physical 1 m box child of
// density 500, both buoyancy 1 over the flat 25 m ground - the prim-cells
// hold-in-place, ScriptGravityFactor is (1 - buoyancy) x the gravity
// modifier (JoltPrim.cs 1812-1819), so neither part moves and the recording
// compares the shape-type rules without a fall.
//
// The deliveries are what the scene makes, at the boundaries the module
// sees: the scene's RemovePhysicalPrim/AddPhysicalPrim counters are
// Scene-level and are not here, and NONE never reaches the actor's own
// setter (JoltPrim.cs 2240-2257, "NONE never reaches here") - the scene
// restores the root's default and keeps the child's none first
// (SceneObjectPart.cs 1937-1960).
//
// - Beat 1, NONE on the lone root: the scene restores the default (prim for
//   a non-mesh part) and hands the actor that value; the setter's PRIM and
//   CONVEX answer re-cooks the shape on the same body (Rebuild, 962-985:
//   SetBodyShape keeping the transform, then SetLoneBodyMass). The body
//   handle is unchanged - asserted - and the kind goes from "hull(mesher)"
//   with one hull to the cells kind with two, the cut box's cell count
//   (prim-cells.txt), with the mesher's closed-mesh volume and factor the
//   cells cook leaves (JoltPrim.cs 369-370, 410-425).
// - Beat 2, the weld: `child.link(root)` (1991-2056) marks the root dirty
//   and welds nothing this heartbeat; beat 3 shows the compound
//   (RebuildCompoundNow, 2070-2131): the child's body is gone, the root's
//   body is one dynamic compound whose BodyMass is the LinksetMass sum
//   (1346-1352) - asserted here bit for bit against the two parts' own
//   Mass readouts - and the rays name each part by its own local id.
// - Beat 4, NONE on the child: the scene keeps none (1937-1946) and removes
//   the actor (1950-1960): RemoveFromPhysics (5166-5182) calls
//   JoltScene.RemovePrim (1134-1142), whose Destroy (986-1020) detaches a
//   welded child with UnlinkChild (2044-2056) so the root rebuilds without
//   it at the next drain. The recording asserts the child's local id is out
//   of the scene's _prims (215-217) at once, and carries the child's world
//   pose and rotation - the delivery data the scene's ApplyPhysics
//   (2335-2367) and AddToPhysics (5039-5157) hand a re-created part. Beat 5
//   shows the root's plain body with its own cells mass and a ray down the
//   child's place that now misses: the terrain stays out of the camera
//   filter, so a miss replies all zeros (camera-cast.txt).
// - Beat 6, switching the child back: ApplyPhysics re-creates the actor
//   through the nine-argument AddPrimShape (1156-1183) and AddToPhysics
//   links it to the root (5123-5133). The new actor is a new body: the
//   recording asserts its handle differs from the first child's. Beat 7
//   shows the re-weld: the compound is back, its BodyMass equals the two
//   parts' Mass sum bit for bit again and is beat 3's bits exactly - the
//   root is still the cells cook beat 1 left and the re-created child
//   weighs its same one-cubic-metre box - asserted; the cook the re-weld
//   uses is the recok line's, and the state's com is the cells shape's.
// - Beats 8-11, the same root deliveries while the root is a compound root,
//   the state a real linkset is in: the setter takes Rebuild's welded
//   branch, RecookLinkedShape (497-511), which re-cooks the part's own
//   shape and marks the linkset dirty; the drain replaces the root's body,
//   asserted by the handle change at beats 9 and 11. Beat 8 sets CONVEX
//   (one hull again): the hull fills the wedge the cells leave open - the
//   convex recording's hull volume bits are this same cut box's - so beat
//   9's BodyMass is the hull root's sum, above beat 3's cells mass,
//   asserted. Beat 10 is NONE restoring prim (cells again): beat 11's
//   BodyMass equals beat 7's and its counts equal beat 7's - the round
//   trip returns the group bit for bit.
//
// The lines: `shape` places a part as Setup leaves it, each carrying its own
// local as its `link`, with the material and rotation read back from the
// live actor (the prim-cells pattern); `mass` holds Setup's cook facts;
// `state`/`counts` are the LinksetOracle readouts; `recok`, `none`, `gone`
// and `readded` are the shape-type deliveries; `round`, `ray` and `reply`
// are the camera query. A delivery beat that leaves the module mid-drain
// (4, 8, 10) records no state or counts: the scene's lazy drain and
// Ferroan's frame path, which replaces the changed part's bodies through
// its sync, only agree at the beats where both have settled. The body
// handles are C#-side facts only - asserted here and written as `same_body`
// - because a handle never surfaces at a boundary the replay compares; the
// state, count, cook, delivery and reply numbers all are. Two reads must
// match. It writes fixtures/jolt-record/shape-type.txt. The pinned checkout
// is not modified.

using System.Reflection;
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
    const int ShapeBeats = 12;
    const uint ShapeRoot = 7601u;
    const uint ShapeChild = 7602u;
    const float ShapeGround = 25f;
    const float ShapeChildDensity = 500f;

    static readonly Vector3 ShapeRootAt = new(64.5f, 96.5f, 30f);
    static readonly Vector3 ShapeChildAt = new(67.5f, 96.5f, 30f);
    static readonly Vector3 ShapeRootSize = new(2f, 3f, 4f);
    static readonly Vector3 ShapeChildSize = new(1f, 1f, 1f);

    const int ShapeRecokLoneBeat = 1;
    const int ShapeLinkBeat = 2;
    const int ShapeWeldedBeat = 3;
    const int ShapeNoneBeat = 4;
    const int ShapeUnlinkedBeat = 5;
    const int ShapeReaddedBeat = 6;
    const int ShapeReweldedBeat = 7;
    const int ShapeConvexBeat = 8;
    const int ShapeRecokedLinkedBeat = 9;
    const int ShapeNoneLinkedBeat = 10;
    const int ShapeEndBeat = 11;

    static string ShapeTypeText()
    {
        string first = CaptureShapeType();
        string second = CaptureShapeType();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("shape-type recording differed between two reads");
        return first;
    }

    static string CaptureShapeType()
    {
        // The lines of each beat in run order, and the three ray rounds with
        // the replies their Simulate produced.
        var beats = new List<string>[ShapeBeats];
        for (int i = 0; i < beats.Length; i++)
            beats[i] = new List<string>();
        var rounds = new List<WeldRound>();
        WeldRound round = null;
        var shapes = new List<string>();
        var masses = new List<string>();

        // The facts the assertions below and the replay compare.
        PhysicsActor root = null;
        PhysicsActor child = null;
        PhysicsActor child2 = null;
        uint firstChildHandle = 0;
        PrimitiveBaseShape childPbs = null;
        Vector3 goneAt = default;
        Quaternion goneRot = default;
        float heartbeats = float.NaN;
        float weldedMass = float.NaN;
        float reweldedMass = float.NaN;
        int reweldedBodies = -1;
        int reweldedShapes = -1;
        string setupRootKind = null;
        int setupRootHulls = -1;
        uint recokedHandle = 0;

        void State(int beat, string name, uint local, PhysicsActor part)
        {
            bool body = BodyIsValid(part);
            Vector3 position = part.Position;
            Quaternion orientation = part.Orientation;
            var line = new StringBuilder();
            line.Append($"state {beat} {name} {local} body {(body ? 1 : 0)} welded {(IsWelded(part) ? 1 : 0)}");
            line.Append($" pos {F(position.X)} {F(position.Y)} {F(position.Z)}");
            line.Append($" rot {F(orientation.X)} {F(orientation.Y)} {F(orientation.Z)} {F(orientation.W)}");
            // The LinksetOracle readout: velocity and spin are read for every
            // part, welded or not, and a welded child's line carries the
            // velocity it held when it was welded (JoltPrim.cs 1571-1573,
            // 1594-1596, ApplyStepState 720-721).
            Vector3 velocity = part.Velocity;
            Vector3 spin = part.RotationalVelocity;
            line.Append($" vel {F(velocity.X)} {F(velocity.Y)} {F(velocity.Z)} ang {F(spin.X)} {F(spin.Y)} {F(spin.Z)}");
            line.Append($" mass {F(part.Mass)} bodymass {F(BodyMassOf(part))}");
            Vector3 com = part.CenterOfMass;
            line.Append($" com {F(com.X)} {F(com.Y)} {F(com.Z)}");
            beats[beat].Add(line.ToString());
        }

        void Counts(int beat, string name, Run run)
        {
            PhysicsCapacityStats stats = run.Capacity;
            beats[beat].Add($"counts {beat} {name} bodies {stats.LiveBodyCount} shapes {stats.LiveShapeCount}");
        }

        // One re-cook delivery: the setter has run, the cook facts are read
        // off the live part, and `same_body` says what the body handles say -
        // 1 for the lone branch, which re-cooks on the same body (asserted
        // here against `before`), 0 for the welded branch, whose drain
        // replaces the root's body (asserted at the next read).
        void Recok(int beat, PhysicsActor part, byte from, byte to, bool linked, bool sameBody, BodyId before)
        {
            BodyId after = BodyOf(part);
            if (!after.IsValid)
                throw new InvalidOperationException("the re-cooked part lost its body");
            if (sameBody && after.Value != before.Value)
                throw new InvalidOperationException("the lone re-cook changed the body");
            string kind = (string)Member(part, "ShapeKind");
            int hulls = (int)Member(part, "HullCount");
            double volume = (double)Member(part, "_massVolume");
            float factor = (float)Member(part, "_massFactor");
            float mass = part.Mass;
            if (!float.IsFinite(mass) || mass <= 0f)
                throw new InvalidOperationException($"the re-cooked part's mass was {mass}");
            beats[beat].Add(
                $"recok {beat} {part.LocalID} from {from} to {to} linked {(linked ? 1 : 0)}"
                + $" same_body {(sameBody ? 1 : 0)} hulls {hulls}"
                + $" volume {D(volume)} factor {F(factor)} kind {kind}");
        }

        var scenario = new Scenario
        {
            Name = "shape-type",
            Description =
                "A physical linkset of a CONVEX cut-box root and a prim box child, weightless on the "
                + "rate-0 harness, walks the scene setter's PRIM_PHYSICS_SHAPE_TYPE rules through the "
                + "Jolt module: NONE on the root re-cooks it to the default on its own body, NONE on "
                + "the child removes its actor and the weld rebuilds without it, switching the child "
                + "back re-creates it and re-welds the group, and the same root deliveries re-cook a "
                + "welded root through RecookLinkedShape and return the group's mass bit for bit.",
            DefaultDuration = _ => ShapeBeats / 11f,
            World = _ => (Enumerable.Repeat(ShapeGround, 256 * 256).ToArray(), 20f),
            Setup = run =>
            {
                if (run.Mesher == null)
                    throw new InvalidOperationException("the harness scene has no mesher");
                if (run.PhysicsScene is not JoltScene)
                    throw new InvalidOperationException("shape-type scene was not Jolt");
                HoldCameraBudget(run.PhysicsScene);
                heartbeats = (float)run.Dt;
                PrimitiveBaseShape pbs = PrimitiveBaseShape.CreateBox();
                pbs.ProfileBegin = 9375;
                // The root joins through the nine-argument AddPrimShape with
                // PRIM_PHYSICS_SHAPE_CONVEX, as AddToPhysics hands the part's
                // own shape type (SceneObjectPart.cs 5051-5061).
                root = run.AsSimulatorAdds(run.PhysicsScene.AddPrimShape(
                    "harness part", pbs, ShapeRootAt, ShapeRootSize, Quaternion.Identity,
                    true, false, (byte)PhysShapeType.convex, ShapeRoot));
                if (root == null)
                    throw new InvalidOperationException("the root part has no actor");
                root.Buoyancy = 1f;
                setupRootKind = (string)Member(root, "ShapeKind");
                setupRootHulls = (int)Member(root, "HullCount");
                if (setupRootKind != "hull(mesher)" || setupRootHulls != 1)
                    throw new InvalidOperationException(
                        $"the CONVEX root cooked as {setupRootKind} with {setupRootHulls} hulls");
                childPbs = PrimitiveBaseShape.CreateBox();
                // The child joins as AddPart makes it: its own add with the
                // part's density of 500, as a core AddPrimShape makes a linked
                // part before the group links it (SceneObjectPart.cs
                // 5039-5157), and linked a heartbeat later.
                child = run.AddPart(childPbs, ShapeChildSize, ShapeChildAt, Quaternion.Identity,
                    true, ShapeChild, null, ShapeChildDensity);
                if (child == null)
                    throw new InvalidOperationException("the child part has no actor");
                child.Buoyancy = 1f;
                firstChildHandle = BodyOf(child).Value;
                if (!BodyOf(child).IsValid)
                    throw new InvalidOperationException("the child part has no body");
                run.Actor = root;
                run.ActorSize = ShapeRootSize;
                shapes.Add(ShapeLine(ShapeRoot, "cut-box", pbs, ShapeRootSize, ShapeRootAt, root, convex: true));
                shapes.Add(ShapeLine(ShapeChild, "box", childPbs, ShapeChildSize, ShapeChildAt, child, convex: false));
                masses.Add(MassLine(ShapeRoot, root));
                masses.Add(MassLine(ShapeChild, child));
                State(0, "placed", ShapeRoot, root);
                State(0, "placed", ShapeChild, child);
                Counts(0, "placed", run);
            },
            Input = run =>
            {
                int beat = run.Heartbeats;
                if (beat >= ShapeBeats || root == null || child == null)
                    return;
                if (round is not null && beat > round.Beat)
                {
                    // Every ray of a round is answered in the Simulate right
                    // after the heartbeat that queued it.
                    RequireAnswered(round.Replies, round.Rays.Count);
                    round = null;
                }
                switch (beat)
                {
                    case 0:
                        // Setup recorded this beat's reads before the first Simulate.
                        break;
                    case ShapeRecokLoneBeat:
                        // NONE on the lone root: the scene restores the default
                        // (a non-mesh part takes prim, SceneObjectPart.cs
                        // 1937-1946) and hands the actor that value.
                        BodyId before = BodyOf(root);
                        root.PhysicsShapeType = (byte)PhysShapeType.prim;
                        Recok(beat, root, (byte)PhysShapeType.convex, (byte)PhysShapeType.prim, linked: false, sameBody: true, before);
                        string kind = (string)Member(root, "ShapeKind");
                        int hulls = (int)Member(root, "HullCount");
                        if (kind == setupRootKind || hulls == setupRootHulls)
                            throw new InvalidOperationException(
                                $"the NONE delivery left the cook at {kind} with {hulls} hulls");
                        State(beat, "recoked", ShapeRoot, root);
                        State(beat, "recoked", ShapeChild, child);
                        Counts(beat, "recoked", run);
                        break;
                    case ShapeLinkBeat:
                        State(beat, "lone", ShapeRoot, root);
                        State(beat, "lone", ShapeChild, child);
                        Counts(beat, "lone", run);
                        beats[beat].Add($"link {beat} {ShapeChild} {ShapeRoot}");
                        child.link(root);
                        // The deferral: the link marks the root dirty and
                        // welds nothing this heartbeat.
                        State(beat, "linked", ShapeRoot, root);
                        State(beat, "linked", ShapeChild, child);
                        Counts(beat, "linked", run);
                        break;
                    case ShapeWeldedBeat:
                        State(beat, "welded", ShapeRoot, root);
                        State(beat, "welded", ShapeChild, child);
                        Counts(beat, "welded", run);
                        if (!IsWelded(child) || BodyIsValid(child))
                            throw new InvalidOperationException("the weld did not take this heartbeat");
                        weldedMass = BodyMassOf(root);
                        // The compound's BodyMass is the LinksetMass sum
                        // (JoltPrim.cs 1346-1352): the two parts' own Mass
                        // readouts added, bit for bit.
                        if (weldedMass != root.Mass + child.Mass)
                            throw new InvalidOperationException(
                                $"the compound mass {weldedMass} is not {root.Mass} + {child.Mass}");
                        if (!(weldedMass > root.Mass && weldedMass > child.Mass))
                            throw new InvalidOperationException(
                                $"the compound mass {weldedMass} is not the parts' sum");
                        round = new WeldRound { Beat = beat };
                        rounds.Add(round);
                        Cast(run, round, "root", new Vector3(root.Position.X, root.Position.Y, root.Position.Z + 5f), 10f);
                        Cast(run, round, "child", new Vector3(child.Position.X, child.Position.Y, child.Position.Z + 5f), 10f);
                        break;
                    case ShapeNoneBeat:
                        // NONE on the child: the scene keeps none on it and
                        // removes its actor, after reading the pose the
                        // re-created part will be handed (ApplyPhysics,
                        // SceneObjectPart.cs 2335-2367).
                        goneAt = child.Position;
                        goneRot = child.Orientation;
                        beats[beat].Add(
                            $"none {beat} {ShapeChild} {ShapeRoot}"
                            + $" pos {F(goneAt.X)} {F(goneAt.Y)} {F(goneAt.Z)}"
                            + $" rot {F(goneRot.X)} {F(goneRot.Y)} {F(goneRot.Z)} {F(goneRot.W)}");
                        run.PhysicsScene.RemovePrim(child);
                        if (InScene(run.PhysicsScene, ShapeChild))
                            throw new InvalidOperationException("the removed child is still in the scene");
                        beats[beat].Add($"gone {beat} {ShapeChild} in_scene 0");
                        break;
                    case ShapeUnlinkedBeat:
                        // The root rebuilt without the child at the drain: its
                        // own plain body and its own cells mass. The destroyed
                        // child is not read again.
                        State(beat, "unlinked", ShapeRoot, root);
                        Counts(beat, "unlinked", run);
                        if (!BodyIsValid(root) || IsWelded(root))
                            throw new InvalidOperationException("the unlinked root lost its body");
                        if (!(BodyMassOf(root) < weldedMass))
                            throw new InvalidOperationException(
                                $"the lone root's mass {BodyMassOf(root)} is not under the compound's {weldedMass}");
                        round = new WeldRound { Beat = beat };
                        rounds.Add(round);
                        Cast(run, round, "root", new Vector3(root.Position.X, root.Position.Y, root.Position.Z + 5f), 10f);
                        Cast(run, round, "gone", new Vector3(goneAt.X, goneAt.Y, goneAt.Z + 5f), 10f);
                        break;
                    case ShapeReaddedBeat:
                        // Switching the child back: ApplyPhysics re-creates the
                        // actor through the nine-argument AddPrimShape and
                        // AddToPhysics links it to the root.
                        child2 = run.AsSimulatorAdds(run.PhysicsScene.AddPrimShape(
                            "harness part", childPbs, goneAt, ShapeChildSize, goneRot,
                            true, false, (byte)PhysShapeType.prim, ShapeChild));
                        if (child2 == null)
                            throw new InvalidOperationException("the re-added child has no actor");
                        child2.Density = ShapeChildDensity;
                        child2.Buoyancy = 1f;
                        if (!InScene(run.PhysicsScene, ShapeChild))
                            throw new InvalidOperationException("the re-added child is not in the scene");
                        if (BodyOf(child2).Value == firstChildHandle)
                            throw new InvalidOperationException("the re-added child reused its old body");
                        beats[beat].Add(
                            $"readded {beat} {ShapeChild} {ShapeRoot} new_body 1"
                            + $" hulls {(int)Member(child2, "HullCount")}"
                            + $" kind {Member(child2, "ShapeKind")}"
                            + $" mass {F(child2.Mass)}");
                        child2.link(root);
                        State(beat, "readded", ShapeRoot, root);
                        State(beat, "readded", ShapeChild, child2);
                        Counts(beat, "readded", run);
                        break;
                    case ShapeReweldedBeat:
                        State(beat, "rewelded", ShapeRoot, root);
                        State(beat, "rewelded", ShapeChild, child2);
                        Counts(beat, "rewelded", run);
                        if (!IsWelded(child2) || BodyIsValid(child2) || !BodyIsValid(root))
                            throw new InvalidOperationException("the re-weld did not take this heartbeat");
                        reweldedMass = BodyMassOf(root);
                        if (reweldedMass != root.Mass + child2.Mass)
                            throw new InvalidOperationException(
                                $"the re-welded mass {reweldedMass} is not {root.Mass} + {child2.Mass}");
                        // The group's mass follows the parts' real volumes,
                        // not the cook's approximation: the cells root weighs
                        // what the hull root weighed, so the re-weld returns
                        // the group to beat 3's mass bits exactly.
                        if (reweldedMass != weldedMass)
                            throw new InvalidOperationException(
                                $"the re-weld returned {reweldedMass}, not the welded group's {weldedMass}");
                        reweldedBodies = run.Capacity.LiveBodyCount;
                        reweldedShapes = run.Capacity.LiveShapeCount;
                        round = new WeldRound { Beat = beat };
                        rounds.Add(round);
                        Cast(run, round, "root", new Vector3(root.Position.X, root.Position.Y, root.Position.Z + 5f), 10f);
                        Cast(run, round, "child", new Vector3(child2.Position.X, child2.Position.Y, child2.Position.Z + 5f), 10f);
                        break;
                    case ShapeConvexBeat:
                        // The root while welded takes Rebuild's welded branch,
                        // RecookLinkedShape: the CONVEX set re-cooks its own
                        // shape and marks the linkset dirty; the drain replaces
                        // the root's body this heartbeat's Simulate.
                        recokedHandle = BodyOf(root).Value;
                        root.PhysicsShapeType = (byte)PhysShapeType.convex;
                        Recok(beat, root, (byte)PhysShapeType.prim, (byte)PhysShapeType.convex, linked: true, sameBody: false, before: new BodyId(recokedHandle));
                        break;
                    case ShapeRecokedLinkedBeat:
                        State(beat, "recoked-linked", ShapeRoot, root);
                        State(beat, "recoked-linked", ShapeChild, child2);
                        Counts(beat, "recoked-linked", run);
                        if (!IsWelded(child2) || BodyIsValid(child2) || !BodyIsValid(root))
                            throw new InvalidOperationException("the re-cooked root lost its child or its body");
                        if (BodyOf(root).Value == recokedHandle)
                            throw new InvalidOperationException("the welded re-cook did not replace the root's body");
                        float convexed = BodyMassOf(root);
                        if (convexed != root.Mass + child2.Mass)
                            throw new InvalidOperationException(
                                $"the CONVEX re-cook's group mass {convexed} is not {root.Mass} + {child2.Mass}");
                        // The hull fills the wedge the cells leave open - the
                        // convex recording's hull volume bits are this same
                        // cut box's - so the CONVEX re-cook weighs more than
                        // the cells cook did, and the group with it.
                        if (!(convexed > weldedMass))
                            throw new InvalidOperationException(
                                $"the CONVEX re-cook returned {convexed}, not above the cells' {weldedMass}");
                        break;
                    case ShapeNoneLinkedBeat:
                        // NONE on the welded root: the default (prim) again,
                        // through the same welded branch.
                        recokedHandle = BodyOf(root).Value;
                        root.PhysicsShapeType = (byte)PhysShapeType.prim;
                        Recok(beat, root, (byte)PhysShapeType.convex, (byte)PhysShapeType.prim, linked: true, sameBody: false, before: new BodyId(recokedHandle));
                        break;
                    case ShapeEndBeat:
                        State(beat, "end", ShapeRoot, root);
                        State(beat, "end", ShapeChild, child2);
                        Counts(beat, "end", run);
                        if (!IsWelded(child2) || BodyIsValid(child2) || !BodyIsValid(root))
                            throw new InvalidOperationException("the final read lost the weld");
                        if (BodyOf(root).Value == recokedHandle)
                            throw new InvalidOperationException("the NONE restore did not replace the root's body");
                        if (BodyMassOf(root) != reweldedMass)
                            throw new InvalidOperationException(
                                $"the round trip returned {BodyMassOf(root)}, not the re-welded group's {reweldedMass}");
                        if (run.Capacity.LiveBodyCount != reweldedBodies || run.Capacity.LiveShapeCount != reweldedShapes)
                            throw new InvalidOperationException("the final counts differ from the re-welded group's");
                        break;
                }
            },
        };
        Harness.Run(scenario, new HarnessOptions
        {
            RateHz = 11,
            PhysicsRateHz = 0,
            Duration = ShapeBeats / 11f,
            WarmUpStep = false,
        });
        if (rounds.Count != 3)
            throw new InvalidOperationException("shape-type rounds " + rounds.Count);
        foreach (WeldRound r in rounds)
        {
            RequireAnswered(r.Replies, r.Rays.Count);
            // Rounds A and C name the parts on the compound; round B's gone
            // ray must miss: the terrain stays out of the camera filter
            // (camera-cast.txt), and a miss replies all zeros.
            ExpectReply(r, "root", true, ShapeRoot);
            if (r.Beat == ShapeUnlinkedBeat)
                ExpectReply(r, "gone", false, 0);
            else
                ExpectReply(r, "child", true, ShapeChild);
        }

        var text = new StringBuilder(FormatLine);
        text.Append('\n');
        text.Append("scenario shape-type\n");
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("source setter SceneObjectPart.cs 1857-1866 1929-1976 2335-2367 5039-5157 5166-5182\n");
        text.Append("source prim JoltPrim.cs 246-277 369-370 410-425 497-511 962-985 986-1020 1223-1241 1346-1352 1784-1819 2044-2056 2070-2131 2240-2257\n");
        text.Append("source scene JoltScene.cs 215-217 1134-1183 2681-2741 2752-2811\n");
        text.Append("source enum ExtraPhysicsData.cs 30-38\n");
        text.Append("terrain ").Append(F(ShapeGround)).Append('\n');
        text.Append("rate_hz 11\n");
        text.Append("physics_rate_hz 0\n");
        text.Append("heartbeat ").Append(F(heartbeats)).Append('\n');
        text.Append("heartbeats ").Append(ShapeBeats).Append('\n');
        foreach (string shape in shapes)
            text.Append(shape).Append('\n');
        foreach (string mass in masses)
            text.Append(mass).Append('\n');
        foreach (string line in beats.SelectMany(list => list))
            text.Append(line).Append('\n');
        foreach (WeldRound r in rounds)
        {
            text.Append("round ").Append(r.Beat).Append('\n');
            foreach (string ray in r.Rays)
                text.Append(ray).Append('\n');
            foreach (string reply in r.Replies)
                text.Append(reply).Append('\n');
        }
        return text.ToString().Replace("\r\n", "\n");
    }

    // One part's shape line: the fields the replay places it from, with the
    // material and rotation read back from the live actor after its add (the
    // prim-cells pattern), so a replay reads what the harness gave the part,
    // not literals of its own.
    static string ShapeLine(uint local, string kind, PrimitiveBaseShape pbs, Vector3 size,
                            Vector3 at, PhysicsActor part, bool convex)
    {
        Quaternion held = part.Orientation;
        return $"shape {local} kind {kind}"
            + $" profile {pbs.ProfileCurve} path {pbs.PathCurve}"
            + $" begin {pbs.ProfileBegin} end {pbs.ProfileEnd}"
            + $" hollow {pbs.ProfileHollow}"
            + " physical 1 buoyancy 1"
            + $" convex {(convex ? 1 : 0)}"
            + $" size {F(size.X)} {F(size.Y)} {F(size.Z)}"
            + $" pos {F(at.X)} {F(at.Y)} {F(at.Z)}"
            + " scale 100 100"
            + $" density {F((float)Member(part, "Density"))}"
            + $" friction {F((float)Member(part, "Friction"))}"
            + $" restitution {F((float)Member(part, "Restitution"))}"
            + $" gravity {F((float)Member(part, "GravModifier"))}"
            + $" rot {F(held.X)} {F(held.Y)} {F(held.Z)} {F(held.W)}"
            + $" link {local}";
    }

    // The cook facts Setup left on each actor: the hull count, the real
    // volume, the factor over the cooked shape's own, and the kind
    // (JoltPrim.cs 369-370, 410-425). The hull cook leaves the volume 0; the
    // cells cook leaves the mesher's closed-mesh volume (prim-cells.txt).
    static string MassLine(uint local, PhysicsActor part) =>
        $"mass {local}"
        + $" hulls {(int)Member(part, "HullCount")}"
        + $" volume {D((double)Member(part, "_massVolume"))}"
        + $" factor {F((float)Member(part, "_massFactor"))}"
        + $" kind {Member(part, "ShapeKind")}";

    static BodyId BodyOf(PhysicsActor part) => (BodyId)Member(part, "BodyHandle");

    // Whether the scene still holds the part: RemovePrim takes it out of
    // _prims (JoltScene.cs 1134-1142) and AddPrimShape puts a new actor back
    // (1156-1183). The table is an internal Dictionary on JoltScene.
    static bool InScene(PhysicsScene scene, uint local)
    {
        object table = Member(scene, "Prims");
        MethodInfo containsKey = table.GetType().GetMethod("ContainsKey")
            ?? throw new InvalidOperationException("the prims table has no ContainsKey");
        return (bool)containsKey.Invoke(table, new object[] { local });
    }

    static void ExpectReply(WeldRound round, string name, bool hit, uint id)
    {
        string want = $"reply {name} hit {(hit ? 1 : 0)}";
        foreach (string line in round.Replies)
        {
            if (!line.StartsWith(want, StringComparison.Ordinal))
                continue;
            int at = line.IndexOf(" id ", StringComparison.Ordinal);
            string value = at < 0 ? string.Empty : line[(at + 4)..];
            int space = value.IndexOf(' ');
            if (space >= 0)
                value = value[..space];
            if (value != id.ToString())
                throw new InvalidOperationException(
                    $"the {name} ray answered id {value}, not {id}");
            return;
        }
        throw new InvalidOperationException($"the {name} ray has no {want} reply");
    }
}