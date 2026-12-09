// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// A physical linkset of two uncut cylinders, recorded at the pin's 11 Hz
// heartbeat and 45 Hz physics rate on the deterministic linux-x64 joltc.
//
// Why this recording exists next to `linkset.txt`: every part in that one is
// an axis-aligned box, and a box's `_axisCorrection` is the identity
// (JoltScene.cs 1220, 1235-1238), so nothing there can tell the Rust readout
// of a part whose correction is not the identity from one that never applied
// it. `JoltPrim`'s cylinder is the only analytic shape the pin cooks with a
// correction: `CookPrimShape`'s Circle-on-Straight branch sets
// `axisCorrection = CreateFromAxisAngle(UnitX, PI/2)` and cooks
// `CreateCylinderShape(size.Z/2, size.X/2)` (JoltScene.cs 1250-1259), because
// Jolt's cylinder axis is Y while an SL cylinder's is Z. Four reads then turn
// on it, and this recording pins each against the pin's own numbers:
//
// - `BodyOrientationOf(_orientation) = Multiply(_axisCorrection, primRot)`
//   (JoltPrim.cs 237) is what the body is created with, so a lone cylinder's
//   body rotation is the correction times its prim rotation.
// - `ApplyStepState` hands OpenSim back
//   `Multiply(Conjugate(_axisCorrection), bodyRotation)` (JoltPrim.cs 693),
//   the prim rotation the drain caches and the getter answers. With the
//   correction dropped that readout is the body rotation instead, which for
//   the upright root is the correction itself and not the identity.
// - `OwnCenterOfMass` turns the shape's centre by
//   `Multiply(own.AxisCorrection, primRot)` (JoltPrim.cs 1500), for a lone
//   part and for a welded child alike - the child's own correction, read
//   through its `OwnMass` (1258, 1275), not its root's.
// - `RebuildCompoundNow` lays each child out at
//   `Multiply(invRoot, c.BodyOrientationOf(c._orientation))` (JoltPrim.cs
//   2119), so the compound's child orientation - and with it the whole
//   linkset's inertia, which is what the spin at beat 3 reads back - carries
//   the child's correction. A child welded with the identity instead lies at
//   a different angle and the linkset precesses differently.
//
// The parts: the root is an upright 1 m diameter, 2 m tall cylinder of
// density 1000; the child is the same cylinder of density 500, tipped a
// quarter turn about X so its turn is a real change of axis and not a spin
// about its own, 1.5 m north of the root. The timeline walks the three paths
// the correction touches in one run: both parts lone with bodies of their own
// (beat 0), the deferred link (beat 1), the weld (beat 2), a Z spin on the
// root four beats before a `delink` (beats 3 and 4) - which gives the child
// back a body created at the pose the root carried it, so its correction has
// to survive the weld to be read back - and the two beats after (5, 6). The
// delink's own numbers are carried as `linkset.txt` carries them, and the
// upstream rules are checked here so a recording can never hold a delink that
// proves nothing.
//
// The lines are `linkset.txt`'s, with one addition: a `shape` line carries
// `kind box` or `kind cylinder`, and a cylinder's `size` is the prim's own
// X, Y and Z in metres, X equal to Y as the fast path requires.
//
// JoltPrim is internal at the pin, so BodyMass, BodyHandle and IsWeldedChild
// are read through the part's runtime type. Two reads must match. It writes
// fixtures/jolt-record/linkset-cyl.txt.
// The pinned checkout is not modified.

using System.Reflection;
using System.Text;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Region.PhysicsModules.Jolt.Backend;
using OpenSim.Region.PhysicsModules.Jolt.Harness;
using OpenSim.Region.PhysicsModules.SharedBase;

namespace Ferroan.JoltConfigOracle;

static partial class RecordOracle
{
    const uint CylRoot = 7461u;
    const uint CylChild = 7462u;
    const int CylBeats = 7;
    const float CylRootDensity = 1000f;
    const float CylChildDensity = 500f;
    const int CylLinkBeat = 1;
    const int CylSpinBeat = 3;
    const int CylDelinkBeat = 4;
    /// The child is this far north of the root, along the root's own Y.
    const float CylOffset = 1.5f;

    static readonly Vector3 CylRootAt = new(128.5f, 64.5f, 40f);
    static readonly Vector3 CylChildAt = new(128.5f, 66f, 40f);
    /// A 1 m diameter, 2 m tall cylinder: X equals Y is what the fast path
    /// requires and Z is the height along the prim's own axis.
    static readonly Vector3 CylSize = new(1f, 1f, 2f);
    /// A quarter turn about X, which tips the cylinder onto its side. About Z
    /// it would be a spin about the cylinder's own axis and change nothing.
    static readonly Quaternion CylChildTurn = Quaternion.CreateFromEulers(MathF.PI / 2f, 0f, 0f);
    static readonly Vector3 CylSpin = new(0f, 0f, 2f);

    static string LinksetCylText()
    {
        string first = CaptureLinksetCyl();
        string second = CaptureLinksetCyl();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("linkset-cyl recording differed between two reads");
        return first;
    }

    static string CaptureLinksetCyl()
    {
        var beats = new List<string>[CylBeats];
        for (int i = 0; i < beats.Length; i++)
            beats[i] = new List<string>();
        var actors = new Dictionary<uint, PhysicsActor>();

        void State(int beat, string name, uint local, PhysicsActor part)
        {
            bool body = BodyIsValid(part);
            Vector3 position = part.Position;
            Quaternion orientation = part.Orientation;
            var line = new StringBuilder();
            line.Append($"state {beat} {name} {local} body {(body ? 1 : 0)} welded {(IsWelded(part) ? 1 : 0)}");
            line.Append($" pos {F(position.X)} {F(position.Y)} {F(position.Z)}");
            line.Append($" rot {F(orientation.X)} {F(orientation.Y)} {F(orientation.Z)} {F(orientation.W)}");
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

        var scenario = new Scenario
        {
            Name = "linkset-cyl",
            DefaultDuration = _ => CylBeats / 11f,
            World = _ => (Enumerable.Repeat(25f, 256 * 256).ToArray(), 20f),
            Setup = run =>
            {
                PhysicsActor root = run.AddPart(CylinderStraight(), CylSize, CylRootAt, Quaternion.Identity, true, CylRoot);
                // The child joins as a part of its own, as core's AddPrimShape
                // makes it before the group links it; the harness links only
                // when AddPart is handed a root.
                PhysicsActor child = run.AddPart(CylinderStraight(), CylSize, CylChildAt, CylChildTurn, true, CylChild, null, CylChildDensity);
                actors[CylRoot] = root;
                actors[CylChild] = child;
                run.Actor = root;
                run.ActorSize = CylSize;
                State(0, "lone", CylRoot, root);
                State(0, "lone", CylChild, child);
                Counts(0, "lone", run);
            },
            Input = run =>
            {
                int beat = run.Heartbeats;
                if (beat >= CylBeats)
                    return;
                PhysicsActor root = actors[CylRoot];
                PhysicsActor child = actors[CylChild];
                switch (beat)
                {
                    case 0:
                        // Setup recorded this beat's states before the first Simulate.
                        break;
                    case CylLinkBeat:
                        State(beat, "lone-fall", CylRoot, root);
                        State(beat, "lone-fall", CylChild, child);
                        Counts(beat, "lone-fall", run);
                        beats[beat].Add($"link {beat} {CylChild} {CylRoot}");
                        child.link(root);
                        // The deferral: link records the membership and marks
                        // the root dirty and welds nothing (JoltPrim.cs
                        // 2022-2042), so this beat's state still shows the
                        // child's own body and the old counts.
                        State(beat, "linked", CylRoot, root);
                        State(beat, "linked", CylChild, child);
                        Counts(beat, "linked", run);
                        break;
                    case CylSpinBeat:
                        State(beat, "welded-fall", CylRoot, root);
                        State(beat, "welded-fall", CylChild, child);
                        Counts(beat, "welded-fall", run);
                        beats[beat].Add($"spin {beat} {CylRoot} {F(CylSpin.X)} {F(CylSpin.Y)} {F(CylSpin.Z)}");
                        root.RotationalVelocity = CylSpin;
                        break;
                    case CylDelinkBeat:
                        State(beat, "welded-fall", CylRoot, root);
                        State(beat, "welded-fall", CylChild, child);
                        Counts(beat, "welded-fall", run);
                        Vector3 rootVelocity = root.Velocity;
                        Vector3 rootSpin = root.RotationalVelocity;
                        Vector3 offset = child.Position - root.Position;
                        beats[beat].Add($"delink {beat} {CylChild}");
                        child.delink();
                        Vector3 partVelocity = child.Velocity;
                        beats[beat].Add($"carry {beat} rootvel {F(rootVelocity.X)} {F(rootVelocity.Y)} {F(rootVelocity.Z)} roots {F(rootSpin.X)} {F(rootSpin.Y)} {F(rootSpin.Z)} offset {F(offset.X)} {F(offset.Y)} {F(offset.Z)} partvel {F(partVelocity.X)} {F(partVelocity.Y)} {F(partVelocity.Z)}");
                        // DelinkSpinTests.cs 60-65, as in linkset.txt: it was
                        // spinning, the offset is the part's, the part goes on
                        // at the root's velocity plus the cross of the spin and
                        // that offset, and that is more than the root's linear
                        // velocity alone.
                        if (!(rootSpin.Z > 1f))
                            throw new InvalidOperationException($"the linkset was not spinning ({rootSpin})");
                        if (MathF.Abs(offset.Length() - CylOffset) > 0.1f)
                            throw new InvalidOperationException($"the part is not {CylOffset} m from the root ({offset})");
                        Vector3 expected = rootVelocity + Vector3.Cross(rootSpin, offset);
                        if ((partVelocity - expected).Length() >= 0.05f)
                            throw new InvalidOperationException($"part velocity {partVelocity}, expected {expected}");
                        if ((partVelocity - rootVelocity).Length() <= 1f)
                            throw new InvalidOperationException("the part only took the root's linear velocity");
                        // The state right after the delink and before this
                        // heartbeat's drain: the child has its own body again,
                        // created at the pose the root carried it, and the root
                        // still holds the old compound.
                        State(beat, "delinked", CylRoot, root);
                        State(beat, "delinked", CylChild, child);
                        Counts(beat, "delinked", run);
                        break;
                    default:
                        string name = beat < CylDelinkBeat ? "welded-fall" : "after";
                        State(beat, name, CylRoot, root);
                        State(beat, name, CylChild, child);
                        Counts(beat, name, run);
                        break;
                }
            },
        };
        Harness.Run(scenario, new HarnessOptions { RateHz = 11, PhysicsRateHz = 45, Duration = CylBeats / 11f, WarmUpStep = false });

        var text = new StringBuilder("format 1\n");
        text.Append("scenario linkset-cyl\n");
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("source JoltScene.cs 1217-1276 2752-2783 2796-2811\n");
        text.Append("prim JoltPrim.cs 237 409-421 678-727 1250-1285 1453-1546 1569-1605 1991-2056 2070-2131\n");
        text.Append("test DelinkSpinTests.cs 24-66 LinksetTests.cs 470-511 MassReadoutTests.cs 178-227\n");
        text.Append("terrain 41C80000\n");
        text.Append("rate_hz 11\n");
        text.Append("physics_rate_hz 45\n");
        text.Append("heartbeats ").Append(CylBeats).Append('\n');
        text.Append($"shape {CylRoot} kind cylinder size {F(CylSize.X)} {F(CylSize.Y)} {F(CylSize.Z)} pos {F(CylRootAt.X)} {F(CylRootAt.Y)} {F(CylRootAt.Z)} rot {F(0f)} {F(0f)} {F(0f)} {F(1f)} density {F(CylRootDensity)} restitution {F(0.5f)} link {CylRoot}\n");
        text.Append($"shape {CylChild} kind cylinder size {F(CylSize.X)} {F(CylSize.Y)} {F(CylSize.Z)} pos {F(CylChildAt.X)} {F(CylChildAt.Y)} {F(CylChildAt.Z)} rot {F(CylChildTurn.X)} {F(CylChildTurn.Y)} {F(CylChildTurn.Z)} {F(CylChildTurn.W)} density {F(CylChildDensity)} restitution {F(0.5f)} link {CylChild}\n");
        foreach (string line in beats.SelectMany(list => list))
            text.Append(line).Append('\n');
        return text.ToString().Replace("\r\n", "\n");
    }

    /// The profile and path a real cylinder prim carries: Circle on a straight
    /// extrusion, which is what `CookPrimShape`'s fast path takes (1253-1259).
    /// `PrimitiveBaseShape.CreateCylinder()` is Square on Curve1 - an SL tube -
    /// and the comment at 1188-1189 says the classification follows the
    /// prim's own fields, not that factory.
    static PrimitiveBaseShape CylinderStraight()
    {
        PrimitiveBaseShape shape = PrimitiveBaseShape.CreateBox();
        shape.ProfileShape = ProfileShape.Circle;
        shape.PathCurve = (byte)Extrusion.Straight;
        return shape;
    }
}
