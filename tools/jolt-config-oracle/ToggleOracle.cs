// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// A live uncut toggle. Physical off and on recreates the body. Phantom and
// volume detect keep the body id and only change its layer. Phantom falls
// through a static slab. Volume detect then wins over phantom.

using System.Globalization;
using System.Text;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Region.PhysicsModules.Jolt;
using OpenSim.Region.PhysicsModules.Jolt.Harness;
using OpenSim.Region.PhysicsModules.SharedBase;

namespace Ferroan.JoltConfigOracle;

static partial class RecordOracle
{
    const float ToggleField = 10f;
    const int ToggleThrough = 10;

    static string ToggleText()
    {
        string first = CaptureToggle();
        string second = CaptureToggle();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("toggle recording differed between two reads");
        return first;
    }

    static string CaptureToggle()
    {
        var snaps = new List<string>();
        float gravityZ = float.NaN;
        float damping = float.NaN;
        float heartbeat = float.NaN;
        int collisionSteps = -1;
        PhysicsActor box = null;
        PhysicsActor slab = null;
        var start = new Vector3(96f, 64f, 30f);

        void Snap(string phase, int step)
        {
            if (box == null)
                throw new InvalidOperationException("toggle box was not created");
            Vector3 pos = box.Position;
            Vector3 vel = box.Velocity;
            snaps.Add(
                "phase " + phase
                + " step " + step.ToString(CultureInfo.InvariantCulture)
                + " handle " + ToggleHandle(box).ToString(CultureInfo.InvariantCulture)
                + " is_physical " + OnOff(box.IsPhysical)
                + " is_phantom " + OnOff(box.Phantom)
                + " is_volume " + OnOff(box.IsVolumeDtc)
                + " layer " + BodyLayerName(box)
                + " motion " + BodyMotionName(box)
                + " px " + F(pos.X) + " py " + F(pos.Y) + " pz " + F(pos.Z)
                + " vx " + F(vel.X) + " vy " + F(vel.Y) + " vz " + F(vel.Z));
        }

        var scenario = new Scenario
        {
            Name = "toggle",
            DefaultDuration = _ => (ToggleThrough + 1) / 11f,
            Setup = run =>
            {
                if (run.PhysicsScene is not JoltScene scene)
                    throw new InvalidOperationException("toggle scene was not Jolt");
                int region = (int)Member(scene, "_regionSizeX");
                float[] map = new float[region * region];
                for (int i = 0; i < map.Length; i++)
                    map[i] = ToggleField;
                scene.SetTerrain(map);
                object gravity = Member(scene, "DefaultGravity");
                gravityZ = Component(gravity, "Z");
                damping = (float)Member(scene, "PrimLinearDamping");
                collisionSteps = (int)Member(scene, "CollisionSteps");
                heartbeat = (float)run.Dt;
                PrimitiveBaseShape shape = PrimitiveBaseShape.CreateBox();
                var size = new Vector3(1f, 1f, 1f);
                box = run.AddPart(shape, size, start, Quaternion.Identity, true, 7601);
                slab = run.AddPart(
                    shape, new Vector3(3f, 3f, 0.5f), new Vector3(96f, 64f, 27.75f),
                    Quaternion.Identity, false, 7602);
                run.Actor = box;
                run.ActorSize = size;
                Snap("born", 0);
            },
            Input = run =>
            {
                if (box == null)
                    return;
                if (run.Heartbeats == 1)
                {
                    box.IsPhysical = false;
                    Snap("static", run.Heartbeats);
                }
                else if (run.Heartbeats == 2)
                {
                    box.IsPhysical = true;
                    Snap("dynamic", run.Heartbeats);
                }
                else if (run.Heartbeats == 3)
                {
                    box.Phantom = true;
                    Snap("phantom", run.Heartbeats);
                }
                else if (run.Heartbeats == ToggleThrough)
                {
                    Snap("through", run.Heartbeats);
                    box.SetVolumeDetect(1);
                    Snap("sensor", run.Heartbeats);
                }
            },
        };
        RunResult result = Harness.Run(scenario, new HarnessOptions
        {
            RateHz = 11.0,
            PhysicsRateHz = 0.0,
            Duration = (ToggleThrough + 1) / 11f,
            WarmUpStep = false,
        });
        if (result.PhysicsRateHz != 0)
            throw new InvalidOperationException("toggle physics rate was not 0");
        if (snaps.Count != 6)
            throw new InvalidOperationException("toggle snaps were " + snaps.Count.ToString(CultureInfo.InvariantCulture));
        if (slab == null)
            throw new InvalidOperationException("toggle slab was not created");
        float slabBottom = slab.Position.Z - slab.Size.Z * 0.5f;
        RequireToggle(snaps, slabBottom, gravityZ);

        var text = new StringBuilder();
        text.Append("format 1\n");
        text.Append("channel harness\n");
        text.Append("scenario toggle\n");
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("source_physical JoltPrim.cs 1168-1218\n");
        text.Append("source_phantom JoltPrim.cs 2229-2237\n");
        text.Append("source_detect JoltPrim.cs 2215-2220\n");
        text.Append("source_layer JoltPrim.cs 2257-2267\n");
        text.Append("source_body JoltPrim.cs 241-245\n");
        text.Append("rate_hz 11\n");
        text.Append("physics_rate_hz 0\n");
        text.Append("reads 2\n");
        text.Append("beats 0 1 2 3 10\n");
        text.Append("collision_steps ").Append(collisionSteps.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("gravity_z ").Append(F(gravityZ)).Append('\n');
        text.Append("linear_damping ").Append(F(damping)).Append('\n');
        text.Append("heartbeat ").Append(F(heartbeat)).Append('\n');
        text.Append("field_z ").Append(F(ToggleField)).Append('\n');
        text.Append("slab_bottom ").Append(F(slabBottom)).Append('\n');
        text.Append('\n');
        foreach (string line in snaps)
            text.Append(line).Append('\n');
        text.Append(CaptureSpin());
        return text.ToString();
    }

    // A tipped spinning box. Physical off and on recreate the body. Pin9
    // copies orientation and angular velocity into that body (JoltPrim.cs
    // 569-575, 1173-1183, 1209-1218). No heartbeat runs, so the spin does not
    // integrate. The body orientation is TryGetBodyState, which is the
    // backend rotation rather than the actor cache.
    static string CaptureSpin()
    {
        var lines = new List<string>();
        PhysicsActor box = null;
        var prim = new Quaternion(0.5f, 0.5f, 0.5f, 0.5f);
        var spin = new Vector3(0.25f, -0.5f, 0.75f);

        void Snap(string phase)
        {
            if (box == null)
                throw new InvalidOperationException("spin box was not created");
            object state = ToggleBodyState(box);
            object orientation = Member(state, "Orientation");
            object angular = Member(state, "AngularVelocity");
            lines.Add(
                "phase " + phase
                + " handle " + ToggleHandle(box).ToString(CultureInfo.InvariantCulture)
                + " qx " + F(Component(orientation, "X"))
                + " qy " + F(Component(orientation, "Y"))
                + " qz " + F(Component(orientation, "Z"))
                + " qw " + F(Component(orientation, "W"))
                + " ax " + F(Component(angular, "X"))
                + " ay " + F(Component(angular, "Y"))
                + " az " + F(Component(angular, "Z")));
        }

        var scenario = new Scenario
        {
            Name = "toggle-spin",
            DefaultDuration = _ => 0f,
            Setup = run =>
            {
                if (run.PhysicsScene is not JoltScene scene)
                    throw new InvalidOperationException("spin scene was not Jolt");
                int region = (int)Member(scene, "_regionSizeX");
                float[] map = new float[region * region];
                for (int i = 0; i < map.Length; i++)
                    map[i] = ToggleField;
                scene.SetTerrain(map);
                PrimitiveBaseShape shape = PrimitiveBaseShape.CreateBox();
                var size = new Vector3(1f, 1f, 1f);
                box = run.AddPart(shape, size, new Vector3(96f, 64f, 40f), prim, true, 7603);
                box.RotationalVelocity = spin;
                Snap("spin-born");
                box.IsPhysical = false;
                Snap("spin-static");
                box.IsPhysical = true;
                Snap("spin-dynamic");
            },
            Input = _ => { },
        };
        _ = Harness.Run(scenario, new HarnessOptions
        {
            RateHz = 11.0,
            PhysicsRateHz = 0.0,
            Duration = 0f,
            WarmUpStep = false,
        });
        if (lines.Count != 3)
            throw new InvalidOperationException("spin snaps were " + lines.Count.ToString(CultureInfo.InvariantCulture));
        RequireSpin(lines);
        var text = new StringBuilder();
        text.Append("spin_source JoltPrim.cs 569-575\n");
        text.Append("spin_source JoltPrim.cs 1173-1183\n");
        text.Append("spin_source JoltPrim.cs 1209-1218\n");
        text.Append("spin_prim 3F000000 3F000000 3F000000 3F000000\n");
        text.Append("spin_rate 3E800000 BF000000 3F400000\n");
        foreach (string line in lines)
            text.Append(line).Append('\n');
        return text.ToString();
    }

    static void RequireSpin(List<string> lines)
    {
        string born = NeedPhase(lines, "spin-born");
        string held = NeedPhase(lines, "spin-static");
        string dynamic = NeedPhase(lines, "spin-dynamic");
        foreach (string axis in new[] { "qx", "qy", "qz", "qw" })
        {
            string bornBits = Field(born, axis);
            if (Field(held, axis) != bornBits || Field(dynamic, axis) != bornBits)
                throw new InvalidOperationException("spin orientation changed on " + axis + " " + born + " | " + held + " | " + dynamic);
        }
        foreach (string axis in new[] { "ax", "ay", "az" })
        {
            if (Field(dynamic, axis) != Field(born, axis))
                throw new InvalidOperationException("spin did not return on " + axis + " " + born + " | " + dynamic);
        }
        if (Field(born, "ax") == "00000000" && Field(born, "ay") == "00000000" && Field(born, "az") == "00000000")
            throw new InvalidOperationException("spin box was not spinning " + born);
    }

    static object ToggleBodyState(PhysicsActor actor)
    {
        object backend = Member(actor, "_backend");
        object body = Member(actor, "_body");
        System.Reflection.MethodInfo tryGet = backend.GetType().GetMethod("TryGetBodyState")
            ?? throw new InvalidOperationException("TryGetBodyState is missing");
        object[] args = { body, null };
        if (tryGet.Invoke(backend, args) is not bool found || !found || args[1] == null)
            throw new InvalidOperationException("toggle body state is missing");
        return args[1];
    }

    static void RequireToggle(List<string> snaps, float slabBottom, float gravityZ)
    {
        if (!float.IsFinite(gravityZ) || gravityZ >= 0f)
            throw new InvalidOperationException("toggle gravity was " + F(gravityZ));
        string born = NeedPhase(snaps, "born");
        string held = NeedPhase(snaps, "static");
        string dynamic = NeedPhase(snaps, "dynamic");
        string phantom = NeedPhase(snaps, "phantom");
        string through = NeedPhase(snaps, "through");
        string sensor = NeedPhase(snaps, "sensor");
        uint bornId = HandleOf(born);
        uint staticId = HandleOf(held);
        uint dynamicId = HandleOf(dynamic);
        uint phantomId = HandleOf(phantom);
        uint throughId = HandleOf(through);
        uint sensorId = HandleOf(sensor);
        if (bornId == 0 || staticId == 0 || staticId == bornId)
            throw new InvalidOperationException("physical off did not recreate the body " + bornId + " " + staticId);
        if (dynamicId == 0 || dynamicId == staticId)
            throw new InvalidOperationException("physical on did not recreate the body " + staticId + " " + dynamicId);
        if (phantomId != dynamicId || Field(phantom, "layer") != "Phantom")
            throw new InvalidOperationException("phantom changed the body or the layer " + phantom);
        if (throughId != phantomId || Field(through, "layer") != "Phantom")
            throw new InvalidOperationException("phantom pass changed the body " + through);
        float z = Bits(Field(through, "pz"));
        if (z >= slabBottom)
            throw new InvalidOperationException("phantom did not pass the slab " + F(z) + " bottom " + F(slabBottom));
        if (sensorId != throughId || Field(sensor, "layer") != "Sensor" || Field(sensor, "is_phantom") != "1" || Field(sensor, "is_volume") != "1")
            throw new InvalidOperationException("volume detect did not win " + sensor);
        if (Field(held, "layer") != "Static" || Field(held, "is_physical") != "0")
            throw new InvalidOperationException("physical off left " + held);
        if (Field(dynamic, "layer") != "Dynamic" || Field(dynamic, "is_physical") != "1")
            throw new InvalidOperationException("physical on left " + dynamic);
    }

    static string NeedPhase(List<string> snaps, string phase)
    {
        string prefix = "phase " + phase + " ";
        foreach (string line in snaps)
        {
            if (line.StartsWith(prefix, StringComparison.Ordinal))
                return line;
        }
        throw new InvalidOperationException("missing " + phase);
    }

    static uint HandleOf(string line)
    {
        if (!uint.TryParse(Field(line, "handle"), NumberStyles.None, CultureInfo.InvariantCulture, out uint handle))
            throw new InvalidOperationException("handle was not a uint");
        return handle;
    }

    static string Field(string line, string key)
    {
        int at = line.IndexOf(" " + key + " ", StringComparison.Ordinal);
        if (at < 0)
            throw new InvalidOperationException(key + " missing");
        int start = at + key.Length + 2;
        int end = line.IndexOf(' ', start);
        if (end < 0)
            end = line.Length;
        return line[start..end];
    }

    static string BodyLayerName(PhysicsActor actor)
    {
        object backend = Member(actor, "_backend");
        object body = Member(actor, "_body");
        object table = Member(backend, "_bodies");
        object raw = Member(body, "Value");
        if (raw is not uint handle)
            throw new InvalidOperationException("body handle is not a uint");
        System.Reflection.MethodInfo tryGet = table.GetType().GetMethod("TryGet")
            ?? throw new InvalidOperationException("TryGet is missing");
        object[] args = { handle, null };
        if (tryGet.Invoke(table, args) is not bool found || !found || args[1] == null)
            throw new InvalidOperationException("toggle body record is missing");
        return Member(args[1], "Layer").ToString() ?? "";
    }

    static string BodyMotionName(PhysicsActor actor)
    {
        object backend = Member(actor, "_backend");
        object body = Member(actor, "_body");
        object table = Member(backend, "_bodies");
        object raw = Member(body, "Value");
        if (raw is not uint handle)
            throw new InvalidOperationException("body handle is not a uint");
        System.Reflection.MethodInfo tryGet = table.GetType().GetMethod("TryGet")
            ?? throw new InvalidOperationException("TryGet is missing");
        object[] args = { handle, null };
        if (tryGet.Invoke(table, args) is not bool found || !found || args[1] == null)
            throw new InvalidOperationException("toggle body record is missing");
        return Member(args[1], "MotionType").ToString() ?? "";
    }

    static string OnOff(bool value) => value ? "1" : "0";

    static uint ToggleHandle(PhysicsActor actor)
    {
        object handle = actor.GetType().GetProperty("BodyHandle", Inst).GetValue(actor);
        if (handle == null)
            throw new InvalidOperationException("body handle is missing");
        object raw = handle.GetType().GetField("Value").GetValue(handle);
        if (raw is not uint value)
            throw new InvalidOperationException("body handle is not a uint");
        return value;
    }
}
