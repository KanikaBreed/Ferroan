// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// The toggle that re-cooks a cut prim (P3.40b / Q136). Three one-metre hollow
// boxes (ProfileHollow 25000) at z=40 over flat 25 m terrain, tipped
// (0.5,0.5,0.5,0.5) and placed non-physical: each is a static body of its
// triangle mesh (kind mesh(mesher)). On the rate-0 harness (PhysicsRateHz = 0,
// 11 Hz beats) the first beat steps the static bodies nowhere, then
// IsPhysical = true at Heartbeats == 1 re-cooks each part to its convex cells
// (kind hulls(prim x4)) and recreates its body (JoltPrim.cs 1168-1221:
// RecreateBody cooks the new shape, drops the old body, creates the new one
// where the object is and releases the old shape), four beats fall, and
// IsPhysical = false at Heartbeats == 5 re-cooks back to the mesh and
// recreates again at the drained mid-fall pose. The second and third prims
// carry Phantom, and Phantom plus volume detect, from their adds, so the layer
// reads show the P3.40 precedence surviving the re-cook: Phantom beats
// Dynamic and Sensor beats both, on the same recreated bodies. Each phase
// reads the actor cache (Position/Velocity), the backend body state
// (TryGetBodyState) and the cook facts (_shapeKind, HullCount, _massVolume,
// _massFactor). Two reads must match. It writes
// fixtures/jolt-record/toggle-cells.txt. The pinned checkout is not modified.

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
    // The beat the physical toggle lands on and the beat it comes back on.
    const int ToggleCellsOnBeat = 1;
    const int ToggleCellsOffBeat = 5;
    const int ToggleCellsFrames = 6;

    // kind, local id, Phantom, volume detect and the placement position.
    static readonly (string Kind, uint Local, bool Phantom, bool Volume, Vector3 Position)[] ToggleCellsPrims =
    {
        ("hollow-box", 7511u, false, false, new Vector3(64.5f, 160.5f, 40f)),
        ("hollow-phantom", 7512u, true, false, new Vector3(80.5f, 160.5f, 40f)),
        ("hollow-volume", 7513u, true, true, new Vector3(96.5f, 160.5f, 40f)),
    };

    const float ToggleCellsSize = 1f;
    const int ToggleCellsTerrain = 25;
    static readonly Quaternion ToggleCellsTilt = new(0.5f, 0.5f, 0.5f, 0.5f);
    const string ToggleCellsTiltBits = "3F000000 3F000000 3F000000 3F000000";

    static PrimitiveBaseShape ToggleCellsShape()
    {
        PrimitiveBaseShape pbs = PrimitiveBaseShape.CreateBox();
        pbs.ProfileHollow = 25000;
        return pbs;
    }

    static string ToggleCellsText()
    {
        string first = CaptureToggleCells();
        string second = CaptureToggleCells();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("toggle-cells recording differed between two reads");
        return first;
    }

    static string CaptureToggleCells()
    {
        var snaps = new List<string>();
        PhysicsActor[] actors = new PhysicsActor[ToggleCellsPrims.Length];
        float gravityZ = float.NaN;
        float damping = float.NaN;
        float heartbeat = float.NaN;
        int collisionSteps = -1;

        void Snap(string name, int step, PhysicsActor box)
        {
            if (box == null)
                throw new InvalidOperationException("toggle-cells actor was not created");
            Vector3 pos = box.Position;
            Vector3 vel = box.Velocity;
            snaps.Add(
                "phase " + name
                + " step " + step.ToString(CultureInfo.InvariantCulture)
                + " handle " + ToggleHandle(box).ToString(CultureInfo.InvariantCulture)
                + " is_physical " + OnOff(box.IsPhysical)
                + " is_phantom " + OnOff(box.Phantom)
                + " is_volume " + OnOff(box.IsVolumeDtc)
                + " layer " + BodyLayerName(box)
                + " motion " + BodyMotionName(box)
                + " active " + CellsActive(box)
                + " px " + F(pos.X) + " py " + F(pos.Y) + " pz " + F(pos.Z)
                + " vx " + F(vel.X) + " vy " + F(vel.Y) + " vz " + F(vel.Z));
            object state = ToggleBodyState(box);
            object position = Member(state, "Position");
            object orientation = Member(state, "Orientation");
            object linear = Member(state, "LinearVelocity");
            object angular = Member(state, "AngularVelocity");
            snaps.Add(
                "body " + name
                + " handle " + ToggleHandle(box).ToString(CultureInfo.InvariantCulture)
                + " bx " + F(Component(position, "X"))
                + " by " + F(Component(position, "Y"))
                + " bz " + F(Component(position, "Z"))
                + " bvx " + F(Component(linear, "X"))
                + " bvy " + F(Component(linear, "Y"))
                + " bvz " + F(Component(linear, "Z"))
                + " qx " + F(Component(orientation, "X"))
                + " qy " + F(Component(orientation, "Y"))
                + " qz " + F(Component(orientation, "Z"))
                + " qw " + F(Component(orientation, "W"))
                + " ax " + F(Component(angular, "X"))
                + " ay " + F(Component(angular, "Y"))
                + " az " + F(Component(angular, "Z")));
            snaps.Add(
                "mass " + box.LocalID.ToString(CultureInfo.InvariantCulture)
                + " phase " + CellsPhaseOf(name)
                + " hulls " + Convert.ToInt32(Member(box, "HullCount"), CultureInfo.InvariantCulture)
                + " volume " + D((double)Member(box, "_massVolume"))
                + " factor " + F((float)Member(box, "_massFactor"))
                + " kind " + Member(box, "_shapeKind"));
        }

        var scenario = new Scenario
        {
            Name = "toggle-cells",
            DefaultDuration = _ => ToggleCellsFrames / 11f,
            World = _ => (Enumerable.Repeat((float)ToggleCellsTerrain, 256 * 256).ToArray(), 20f),
            Setup = run =>
            {
                if (run.Mesher == null)
                    throw new InvalidOperationException("the harness scene has no mesher");
                if (run.PhysicsScene is not JoltScene scene)
                    throw new InvalidOperationException("toggle-cells scene was not Jolt");
                gravityZ = Component(Member(scene, "DefaultGravity"), "Z");
                damping = (float)Member(scene, "PrimLinearDamping");
                collisionSteps = (int)Member(scene, "CollisionSteps");
                heartbeat = (float)run.Dt;
                for (int i = 0; i < ToggleCellsPrims.Length; i++)
                {
                    (string Kind, uint Local, bool Phantom, bool Volume, Vector3 Position) cell = ToggleCellsPrims[i];
                    PrimitiveBaseShape pbs = ToggleCellsShape();
                    actors[i] = run.AddPart(
                        pbs, new Vector3(ToggleCellsSize), cell.Position,
                        ToggleCellsTilt, false, cell.Local);
                    if (cell.Phantom)
                        actors[i].Phantom = true;
                    if (cell.Volume)
                        actors[i].SetVolumeDetect(1);
                    // The material and rotation read back from the actor itself,
                    // so the replay reads what the harness gave each part
                    // (JoltPrim.cs 1292, 1382, 1392, 1436; Orientation 1066).
                    Quaternion held = (Quaternion)Member(actors[i], "Orientation");
                    snaps.Add(
                        "shape " + cell.Local.ToString(CultureInfo.InvariantCulture)
                        + " kind " + cell.Kind
                        + " profile " + ((int)pbs.ProfileCurve).ToString(CultureInfo.InvariantCulture)
                        + " path " + ((int)pbs.PathCurve).ToString(CultureInfo.InvariantCulture)
                        + " begin " + pbs.ProfileBegin.ToString(CultureInfo.InvariantCulture)
                        + " end " + pbs.ProfileEnd.ToString(CultureInfo.InvariantCulture)
                        + " hollow " + pbs.ProfileHollow.ToString(CultureInfo.InvariantCulture)
                        + " physical 0 buoyancy 0 convex 0"
                        + " size " + F(ToggleCellsSize) + " " + F(ToggleCellsSize) + " " + F(ToggleCellsSize)
                        + " pos " + F(cell.Position.X) + " " + F(cell.Position.Y) + " " + F(cell.Position.Z)
                        + " rot " + F(held.X) + " " + F(held.Y) + " " + F(held.Z) + " " + F(held.W)
                        + " scale 100 100"
                        + " density " + F((float)Member(actors[i], "Density"))
                        + " friction " + F((float)Member(actors[i], "Friction"))
                        + " restitution " + F((float)Member(actors[i], "Restitution"))
                        + " gravity " + F((float)Member(actors[i], "GravModifier")));
                    run.Actor = actors[i];
                    run.ActorSize = new Vector3(ToggleCellsSize);
                    Snap("static-" + cell.Local.ToString(CultureInfo.InvariantCulture), 0, actors[i]);
                }
            },
            Input = run =>
            {
                if (actors[0] == null)
                    return;
                if (run.Heartbeats == ToggleCellsOnBeat)
                {
                    for (int i = 0; i < actors.Length; i++)
                    {
                        actors[i].IsPhysical = true;
                        Snap("dynamic-" + ToggleCellsPrims[i].Local.ToString(CultureInfo.InvariantCulture), run.Heartbeats, actors[i]);
                    }
                }
                else if (run.Heartbeats == ToggleCellsOffBeat)
                {
                    for (int i = 0; i < actors.Length; i++)
                    {
                        actors[i].IsPhysical = false;
                        Snap("static2-" + ToggleCellsPrims[i].Local.ToString(CultureInfo.InvariantCulture), run.Heartbeats, actors[i]);
                    }
                }
            },
        };
        RunResult result = Harness.Run(scenario, new HarnessOptions
        {
            RateHz = 11.0,
            PhysicsRateHz = 0.0,
            Duration = ToggleCellsFrames / 11f,
            WarmUpStep = false,
        });
        if (result.PhysicsRateHz != 0)
            throw new InvalidOperationException("toggle-cells physics rate was not 0");
        RequireToggleCells(snaps, gravityZ, collisionSteps);

        var text = new StringBuilder();
        text.Append("format 1\n");
        text.Append("channel harness\n");
        text.Append("scenario toggle-cells\n");
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("source_physical JoltPrim.cs 1168-1221\n");
        text.Append("source_create JoltPrim.cs 531-657\n");
        text.Append("source_drain JoltPrim.cs 678-727\n");
        text.Append("source_cook JoltScene.cs 1217-1290 1691-1712\n");
        text.Append("source_layer JoltPrim.cs 241-245\n");
        text.Append("source_phantom JoltPrim.cs 2229-2237\n");
        text.Append("source_detect JoltPrim.cs 2215-2220\n");
        text.Append("rate_hz 11\n");
        text.Append("physics_rate_hz 0\n");
        text.Append("reads 2\n");
        text.Append("beats ").Append(ToggleCellsOnBeat.ToString(CultureInfo.InvariantCulture)).Append(' ')
            .Append(ToggleCellsOffBeat.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("terrain ").Append(F((float)ToggleCellsTerrain)).Append('\n');
        text.Append("collision_steps ").Append(collisionSteps.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("gravity_z ").Append(F(gravityZ)).Append('\n');
        text.Append("linear_damping ").Append(F(damping)).Append('\n');
        text.Append("heartbeat ").Append(F(heartbeat)).Append('\n');
        text.Append('\n');
        foreach (string line in snaps)
            text.Append(line).Append('\n');
        return text.ToString().Replace("\r\n", "\n");
    }

    // The Active bit of the backend body state (BodyStateFlags.Active).
    static string CellsActive(PhysicsActor actor)
    {
        object state = ToggleBodyState(actor);
        object flags = Member(state, "Flags");
        if (flags is not BodyStateFlags value)
            throw new InvalidOperationException("toggle-cells body flags are not BodyStateFlags");
        return OnOff((value & BodyStateFlags.Active) != 0);
    }

    static string CellsPhaseOf(string name)
    {
        int dash = name.LastIndexOf('-');
        return dash < 0 ? name : name[..dash];
    }

    static void RequireToggleCells(List<string> snaps, float gravityZ, int collisionSteps)
    {
        if (!float.IsFinite(gravityZ) || gravityZ >= 0f)
            throw new InvalidOperationException("toggle-cells gravity was " + F(gravityZ));
        if (collisionSteps < 1)
            throw new InvalidOperationException("toggle-cells collision steps were " + collisionSteps);
        foreach ((string Kind, uint Local, bool Phantom, bool Volume, Vector3 Position) cell in ToggleCellsPrims)
        {
            string local = cell.Local.ToString(CultureInfo.InvariantCulture);
            string held = NeedLine(snaps, "phase static-" + local + " ");
            string dynamic = NeedLine(snaps, "phase dynamic-" + local + " ");
            string back = NeedLine(snaps, "phase static2-" + local + " ");
            string staticLayer = cell.Volume ? "Sensor" : cell.Phantom ? "Phantom" : "Static";
            string dynamicLayer = cell.Volume ? "Sensor" : cell.Phantom ? "Phantom" : "Dynamic";
            // The placed static body: the mesh cook, asleep, at its placement.
            RequirePhase(held, "static-" + local, 0, "0", staticLayer, "Static", "0");
            RequireCacheAt(held, cell.Position, "static-" + local);
            RequireMeshMass(snaps, local, "static");
            // Each recreate takes the slot the removed body freed one
            // generation on, as the handle table does (Remove then Add).
            uint first = CellsHandle(held);
            uint second = CellsHandle(dynamic);
            uint third = CellsHandle(back);
            if (second != first + 0x0100_0000 || third != second + 0x0100_0000)
                throw new InvalidOperationException(
                    "the re-cook did not recreate " + local + "'s body " + first + " " + second + " " + third);
            // The physical toggle re-cooks to the cells and recreates the body
            // where the object is: the new dynamic body, asleep, with the
            // placement pose, and the cells' own cook facts. The layer keeps
            // the P3.40 precedence: phantom beats dynamic, sensor beats both.
            RequirePhase(dynamic, "dynamic-" + local, ToggleCellsOnBeat, "1", dynamicLayer, "Dynamic", "0");
            RequireCacheAt(dynamic, cell.Position, "dynamic-" + local);
            RequireCellsMass(snaps, local, "dynamic");
            // The return toggle re-cooks to the mesh at the drained mid-fall
            // pose: the body fell, and the new static body kept the pose.
            RequirePhase(back, "static2-" + local, ToggleCellsOffBeat, "0", staticLayer, "Static", "0");
            if (!(Bits(Field(back, "pz")) < cell.Position.Z))
                throw new InvalidOperationException("the prims did not fall before the return toggle " + back);
            if (!(Bits(Field(back, "vz")) < 0f))
                throw new InvalidOperationException("the falling prim had no downward velocity " + back);
            if (Field(back, "px") != Field(held, "px") || Field(back, "py") != Field(held, "py"))
                throw new InvalidOperationException("the fall moved the prims sideways " + back);
            RequireMeshMass(snaps, local, "static2");
            // The body state carries the same facts: the tilt survives all
            // three phases and the recreated static body sits where the drain
            // left the falling body.
            foreach (string phase in new[] { "static", "dynamic", "static2" })
            {
                string line = NeedLine(snaps, "body " + phase + "-" + local + " ");
                string orientation = Field(line, "qx") + " " + Field(line, "qy") + " " + Field(line, "qz") + " " + Field(line, "qw");
                if (orientation != ToggleCellsTiltBits)
                    throw new InvalidOperationException("the tilt changed on " + phase + "-" + local + " " + line);
                if (Field(line, "ax") != "00000000" || Field(line, "ay") != "00000000" || Field(line, "az") != "00000000")
                    throw new InvalidOperationException("the prims spun on " + phase + "-" + local + " " + line);
                if (CellsHandle(line) != CellsHandle(phase == "static" ? held : phase == "dynamic" ? dynamic : back))
                    throw new InvalidOperationException("the body line lost its handle on " + phase + "-" + local);
            }
            string bodyBack = NeedLine(snaps, "body static2-" + local + " ");
            if (Field(bodyBack, "bx") != Field(back, "px")
                || Field(bodyBack, "by") != Field(back, "py")
                || Field(bodyBack, "bz") != Field(back, "pz"))
                throw new InvalidOperationException("the recreated static body is not where the drain left it " + bodyBack);
            string bodyDynamic = NeedLine(snaps, "body dynamic-" + local + " ");
            if (Field(bodyDynamic, "bx") != Field(dynamic, "px")
                || Field(bodyDynamic, "by") != Field(dynamic, "py")
                || Field(bodyDynamic, "bz") != Field(dynamic, "pz"))
                throw new InvalidOperationException("the recreated dynamic body is not where the object is " + bodyDynamic);
        }
    }

    static void RequirePhase(string line, string name, int step, string physical, string layer, string motion, string active)
    {
        if (Field(line, "step") != step.ToString(CultureInfo.InvariantCulture))
            throw new InvalidOperationException(name + " step was " + line);
        if (Field(line, "is_physical") != physical)
            throw new InvalidOperationException(name + " is_physical was " + line);
        if (Field(line, "layer") != layer)
            throw new InvalidOperationException(name + " layer was " + line);
        if (Field(line, "motion") != motion)
            throw new InvalidOperationException(name + " motion was " + line);
        if (Field(line, "active") != active)
            throw new InvalidOperationException(name + " active was " + line);
        if (CellsHandle(line) == 0)
            throw new InvalidOperationException(name + " had no body " + line);
    }

    static void RequireCacheAt(string line, Vector3 at, string name)
    {
        if (Field(line, "px") != F(at.X) || Field(line, "py") != F(at.Y) || Field(line, "pz") != F(at.Z))
            throw new InvalidOperationException(name + " was not at its placement " + line);
        if (Field(line, "vx") != "00000000" || Field(line, "vy") != "00000000" || Field(line, "vz") != "00000000")
            throw new InvalidOperationException(name + " was moving before it fell " + line);
    }

    static void RequireCellsMass(List<string> snaps, string local, string phase)
    {
        string line = NeedMass(snaps, local, phase);
        // A one-metre `ProfileHollow` 25000 box cooks to exactly four convex
        // cells at this pin: `prim-cells.txt` records the same box, same size,
        // as `hulls 4 volume 3FE80000F0000330 factor 3F800001`.
        if (int.Parse(Field(line, "hulls"), CultureInfo.InvariantCulture) != 4)
            throw new InvalidOperationException(phase + " did not cook four cells " + line);
        if (!FieldRest(line, "kind").StartsWith("hulls(prim x", StringComparison.Ordinal))
            throw new InvalidOperationException(phase + " kind was " + line);
        if (CellsVolume(line) <= 0d)
            throw new InvalidOperationException(phase + " cells weighed nothing " + line);
    }

    static void RequireMeshMass(List<string> snaps, string local, string phase)
    {
        string line = NeedMass(snaps, local, phase);
        if (int.Parse(Field(line, "hulls"), CultureInfo.InvariantCulture) != 1)
            throw new InvalidOperationException(phase + " was not one shape " + line);
        if (!FieldRest(line, "kind").StartsWith("mesh(mesher)", StringComparison.Ordinal))
            throw new InvalidOperationException(phase + " kind was " + line);
        if (CellsVolume(line) != 0d)
            throw new InvalidOperationException(phase + " mesh weighed something " + line);
        if (Field(line, "factor") != "3F800000")
            throw new InvalidOperationException(phase + " factor was " + line);
    }

    static string NeedMass(List<string> snaps, string local, string phase)
    {
        string prefix = "mass " + local + " phase " + phase + " ";
        foreach (string line in snaps)
        {
            if (line.StartsWith(prefix, StringComparison.Ordinal))
                return line;
        }
        throw new InvalidOperationException("missing " + phase + " mass for " + local);
    }

    static double CellsVolume(string line)
        => BitConverter.Int64BitsToDouble(unchecked((long)ulong.Parse(Field(line, "volume"), NumberStyles.HexNumber)));

    static uint CellsHandle(string line) => uint.Parse(Field(line, "handle"), NumberStyles.None, CultureInfo.InvariantCulture);

    // Field stops at the next space and the cells kind carries one
    // ("hulls(prim x4)", JoltScene.cs 1696), so the kind reads to the end of
    // its line. The kind is the last field of a mass line.
    static string FieldRest(string line, string key)
    {
        int at = line.IndexOf(" " + key + " ", StringComparison.Ordinal);
        if (at < 0)
            throw new InvalidOperationException(key + " missing");
        return line[(at + key.Length + 2)..];
    }

    static string NeedLine(List<string> snaps, string prefix)
    {
        foreach (string line in snaps)
        {
            if (line.StartsWith(prefix, StringComparison.Ordinal))
                return line;
        }
        throw new InvalidOperationException("missing " + prefix.TrimEnd());
    }
}