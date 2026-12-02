// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// One position set and one rotation set of a static support that has a box at rest on it.
// [Jolt] MovedPrimsCarryRiders is on for this run, so the first set takes NoteMoveSet
// (JoltPrim.Kinematic.cs 230-257): the body is made again as a kinematic body, left at
// the pose it had, and StepKinematic (397-423) moves it on the next heartbeat.
// A non-finite position is rejected. The repeated-set series is P3.49.

using System.Globalization;
using System.Reflection;
using System.Text;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Region.PhysicsModules.Jolt;
using OpenSim.Region.PhysicsModules.Jolt.Harness;
using OpenSim.Region.PhysicsModules.SharedBase;

namespace Ferroan.JoltConfigOracle;

static partial class RecordOracle
{
    const float PoseField = 20f;
    const int PoseAsleep = 60;
    const int PoseAfter = PoseAsleep + 1;
    const int PoseRestored = PoseAsleep + 6;

    static string PoseText()
    {
        string first = CapturePose();
        string second = CapturePose();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("pose recording differed between two reads");
        return first;
    }

    static string CapturePose() =>
        CaptureSupport() + CaptureSupport("doubled", scale: 2f) + CaptureSupport("shortened", scale: 0.9f)
        + CaptureSupport("staticYaw", carryRiders: false)
        + CaptureSupport("staticTilt", carryRiders: false, tilt: true) + CaptureZeroStep();

    static Quaternion ScaledTurn(float scale, bool tilt = false)
    {
        var q = tilt ? Quaternion.CreateFromAxisAngle(1f, 0f, 0f, 0.6f)
                     : Quaternion.CreateFromAxisAngle(0f, 0f, 1f, 0.1f);
        return new Quaternion(q.X * scale, q.Y * scale, q.Z * scale, q.W * scale);
    }

    static string CaptureZeroStep()
    {
        var text = new StringBuilder();
        var scenario = new Scenario
        {
            Name = "pose-substeps",
            DefaultDuration = _ => 0f,
            Setup = run =>
            {
                var scene = (JoltScene)run.PhysicsScene;
                var box = run.AddPart(PrimitiveBaseShape.CreateBox(), Vector3.One,
                    new Vector3(128f, 128f, 27f), Quaternion.Identity, true, 7802);
                run.Actor = box;
                box.Orientation = ScaledTurn(2f);
                foreach (float dt in new[] { 0.00001f, 1f / 45f })
                {
                    scene.Simulate(dt);
                    var q = box.Orientation;
                    text.AppendLine("dynamic steps " + Member(Member(scene, "Substeps"), "Steps")
                        + " pending " + OnOff((bool)Member(box, "_activationPending")) + " qz " + F(q.Z) + " qw " + F(q.W));
                }
            },
            Input = _ => { },
        };
        Harness.Run(scenario, new HarnessOptions { RateHz = 11, PhysicsRateHz = 45, Duration = 0, WarmUpStep = false });
        return text.ToString().ReplaceLineEndings("\n");
    }

    static string CaptureSupport(string phase = null, float scale = 1f, bool carryRiders = true, bool tilt = false)
    {
        var lines = new List<string>();
        float gravityZ = float.NaN;
        float damping = float.NaN;
        float heartbeat = float.NaN;
        int collisionSteps = -1;
        PhysicsActor support = null;
        PhysicsActor box = null;
        Vector3 moved = Vector3.Zero;
        Quaternion turned = Quaternion.Identity;

        void SupportLine(string phase)
        {
            if (support == null)
                throw new InvalidOperationException("pose support was not created");
            Vector3 pos = support.Position;
            Quaternion rot = support.Orientation;
            (Vector3 bodyPos, Quaternion bodyRot) = BodyPose(support);
            lines.Add(
                "support " + phase
                + " kinematic " + OnOff(PoseKinematic(support))
                + " handle " + ToggleHandle(support).ToString(CultureInfo.InvariantCulture)
                + " px " + F(pos.X) + " py " + F(pos.Y) + " pz " + F(pos.Z)
                + " qx " + F(rot.X) + " qy " + F(rot.Y) + " qz " + F(rot.Z) + " qw " + F(rot.W)
                + " body_px " + F(bodyPos.X) + " body_py " + F(bodyPos.Y) + " body_pz " + F(bodyPos.Z)
                + " body_qx " + F(bodyRot.X) + " body_qy " + F(bodyRot.Y)
                + " body_qz " + F(bodyRot.Z) + " body_qw " + F(bodyRot.W));
        }

        void BoxLine(string phase)
        {
            if (box == null)
                throw new InvalidOperationException("pose box was not created");
            Vector3 pos = box.Position;
            Vector3 vel = box.Velocity;
            lines.Add(
                "box " + phase
                + " handle " + ToggleHandle(box).ToString(CultureInfo.InvariantCulture)
                + " awake " + OnOff(PoseAwake(box))
                + " px " + F(pos.X) + " py " + F(pos.Y) + " pz " + F(pos.Z)
                + " vx " + F(vel.X) + " vy " + F(vel.Y) + " vz " + F(vel.Z));
        }

        var scenario = new Scenario
        {
            Name = "pose",
            DefaultDuration = _ => (PoseRestored + 1) / 11f,
            Setup = run =>
            {
                if (run.PhysicsScene is not JoltScene scene)
                    throw new InvalidOperationException("pose scene was not Jolt");
                object carry = Member(scene, "MovedPrimsCarryRiders");
                if (carry is not bool on || on != carryRiders)
                    throw new InvalidOperationException("Unexpected MovedPrimsCarryRiders setting");
                int region = (int)Member(scene, "_regionSizeX");
                float[] map = new float[region * region];
                for (int i = 0; i < map.Length; i++)
                    map[i] = PoseField;
                scene.SetTerrain(map);
                object gravity = Member(scene, "DefaultGravity");
                gravityZ = Component(gravity, "Z");
                damping = (float)Member(scene, "PrimLinearDamping");
                collisionSteps = (int)Member(scene, "CollisionSteps");
                heartbeat = (float)run.Dt;
                PrimitiveBaseShape shape = PrimitiveBaseShape.CreateBox();
                support = run.AddPart(
                    shape, new Vector3(4f, 4f, 1f), new Vector3(128f, 128f, 25f),
                    Quaternion.Identity, false, 7801);
                box = run.AddPart(
                    shape, new Vector3(1f, 1f, 1f), new Vector3(128f, 128f, 27f),
                    Quaternion.Identity, true, 7802);
                run.Actor = box;
                run.ActorSize = new Vector3(1f, 1f, 1f);
            },
            Input = run =>
            {
                if (support == null || box == null)
                    return;
                if (phase != null)
                {
                    if (run.Heartbeats == PoseAsleep)
                    {
                        if (carryRiders)
                            support.Position += new Vector3(0.2f, 0, 0);
                        support.Orientation = ScaledTurn(scale, tilt);
                        SupportLine(phase);
                        // Record the actor input, then step Pin9 with the unit target used by D156.
                        if (scale != 1f)
                        {
                            var raw = support.Orientation;
                            float length = MathF.Sqrt(raw.X * raw.X + raw.Y * raw.Y + raw.Z * raw.Z + raw.W * raw.W);
                            support.Orientation = new Quaternion(raw.X / length, raw.Y / length, raw.Z / length, raw.W / length);
                        }
                    }
                    else if (run.Heartbeats == PoseAfter)
                    {
                        SupportLine(phase + "Step");
                        BoxLine(phase + "Step");
                    }
                    return;
                }
                if (run.Heartbeats == PoseAsleep)
                {
                    BoxLine("asleep");
                    SupportLine("before");
                    Vector3 was = support.Position;
                    moved = new Vector3(was.X + 0.2f, was.Y, was.Z);
                    support.Position = moved;
                    SupportLine("moved");
                    turned = Quaternion.CreateFromAxisAngle(0f, 0f, 1f, 0.1f);
                    support.Orientation = turned;
                    SupportLine("turned");
                    support.Orientation = new Quaternion(turned.X * 2, turned.Y * 2, turned.Z * 2, turned.W * 2);
                    SupportLine("scaled");
                    support.Orientation = turned;
                    Vector3 kept = support.Position;
                    support.Position = new Vector3(float.NaN, kept.Y, kept.Z);
                    if (support.Position != kept)
                        throw new InvalidOperationException("non-finite position changed the support");
                    SupportLine("rejected");
                    BoxLine("woken");
                }
                else if (run.Heartbeats == PoseAfter)
                {
                    SupportLine("stepped");
                    BoxLine("after");
                }
                else if (run.Heartbeats == PoseRestored - 1)
                    SupportLine("quiet5");
                else if (run.Heartbeats == PoseRestored)
                    SupportLine("quiet6");
            },
        };
        var options = new HarnessOptions
        {
            RateHz = 11.0,
            PhysicsRateHz = 0.0,
            Duration = (PoseRestored + 1) / 11f,
            WarmUpStep = false,
        };
        options.Jolt["MovedPrimsCarryRiders"] = carryRiders ? "true" : "false";
        RunResult result = Harness.Run(scenario, options);
        if (result.PhysicsRateHz != 0)
            throw new InvalidOperationException("pose physics rate was not 0");
        if (phase != null)
            return string.Join("\n", lines) + "\n";
        RequirePose(lines, moved, turned, gravityZ);

        var text = new StringBuilder();
        text.Append("format 1\n");
        text.Append("channel harness\n");
        text.Append("scenario pose\n");
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("source_position JoltPrim.cs 1046-1082\n");
        text.Append("source_note JoltPrim.Kinematic.cs 230-257\n");
        text.Append("source_step JoltPrim.Kinematic.cs 397-423\n");
        text.Append("source_wake JoltPrim.cs 1126-1136\n");
        text.Append("carriers 1\n");
        text.Append("rate_hz 11\n");
        text.Append("physics_rate_hz 0\n");
        text.Append("reads 2\n");
        text.Append("asleep_beat ").Append(PoseAsleep.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("collision_steps ").Append(collisionSteps.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("gravity_z ").Append(F(gravityZ)).Append('\n');
        text.Append("linear_damping ").Append(F(damping)).Append('\n');
        text.Append("heartbeat ").Append(F(heartbeat)).Append('\n');
        text.Append("field_z ").Append(F(PoseField)).Append('\n');
        text.Append("asked_x ").Append(F(moved.X)).Append('\n');
        text.Append("asked_qx ").Append(F(turned.X)).Append(" qy ").Append(F(turned.Y));
        text.Append(" qz ").Append(F(turned.Z)).Append(" qw ").Append(F(turned.W)).Append('\n');
        text.Append('\n');
        foreach (string line in lines)
            text.Append(line).Append('\n');
        return text.ToString();
    }

    static void RequirePose(List<string> lines, Vector3 moved, Quaternion turned, float gravityZ)
    {
        if (!float.IsFinite(gravityZ) || gravityZ >= 0f)
            throw new InvalidOperationException("pose gravity was " + F(gravityZ));
        string asleep = PoseNeed(lines, "box asleep ");
        if (Token(asleep, "awake") != "0")
            throw new InvalidOperationException("box was not asleep " + asleep);
        string before = PoseNeed(lines, "support before ");
        string movedLine = PoseNeed(lines, "support moved ");
        string turnedLine = PoseNeed(lines, "support turned ");
        string rejected = PoseNeed(lines, "support rejected ");
        string stepped = PoseNeed(lines, "support stepped ");
        if (Token(before, "kinematic") != "0")
            throw new InvalidOperationException("support started kinematic " + before);
        if (Token(movedLine, "kinematic") != "1"
            || Token(turnedLine, "kinematic") != "1"
            || Token(rejected, "kinematic") != "1"
            || Token(stepped, "kinematic") != "1")
            throw new InvalidOperationException("the set did not keep the body kinematic " + movedLine);
        if (Token(before, "handle") == "0" || Token(before, "handle") == Token(movedLine, "handle"))
            throw new InvalidOperationException("the kinematic set did not remake the body " + movedLine);
        if (Token(movedLine, "handle") != Token(turnedLine, "handle")
            || Token(turnedLine, "handle") != Token(rejected, "handle")
            || Token(rejected, "handle") != Token(stepped, "handle"))
            throw new InvalidOperationException("the kinematic body changed again " + stepped);
        if (Token(movedLine, "px") != F(moved.X) || Token(rejected, "px") != F(moved.X) || Token(stepped, "px") != F(moved.X))
            throw new InvalidOperationException("position set was not kept " + movedLine);
        if (Token(movedLine, "body_px") != Token(before, "body_px"))
            throw new InvalidOperationException("the set moved the body before the step " + movedLine);
        if (Token(stepped, "body_px") == Token(before, "body_px"))
            throw new InvalidOperationException("the step left the body where it was " + stepped);
        if (Token(turnedLine, "qx") != F(turned.X) || Token(turnedLine, "qw") != F(turned.W))
            throw new InvalidOperationException("rotation set was not kept " + turnedLine);
        if (Token(before, "qw") == Token(turnedLine, "qw") && Token(before, "qz") == Token(turnedLine, "qz"))
            throw new InvalidOperationException("rotation did not change");
        string woken = PoseNeed(lines, "box woken ");
        string after = PoseNeed(lines, "box after ");
        if (Token(asleep, "handle") != Token(after, "handle"))
            throw new InvalidOperationException("resting box was recreated");
        if (Token(woken, "awake") != "1" && Token(after, "awake") != "1")
            throw new InvalidOperationException("resting box stayed asleep " + woken + " " + after);
    }

    static string PoseNeed(List<string> lines, string prefix)
    {
        foreach (string line in lines)
        {
            if (line.StartsWith(prefix, StringComparison.Ordinal))
                return line;
        }
        throw new InvalidOperationException("missing " + prefix);
    }

    static bool PoseKinematic(PhysicsActor actor)
    {
        object value = Member(actor, "IsKinematicBody");
        if (value is not bool flag)
            throw new InvalidOperationException("IsKinematicBody is not a bool");
        return flag;
    }

    static (Vector3 Position, Quaternion Orientation) BodyPose(PhysicsActor actor)
    {
        object backend = Member(actor, "_backend");
        object body = Member(actor, "_body");
        MethodInfo method = backend.GetType().GetMethod("TryGetBodyState")
            ?? throw new InvalidOperationException("TryGetBodyState is missing");
        object[] args = new object[] { body, null };
        if (method.Invoke(backend, args) is not bool ok || !ok || args[1] == null)
            throw new InvalidOperationException("body state is missing");
        object state = args[1];
        object position = Member(state, "Position");
        object orientation = Member(state, "Orientation");
        return (
            new Vector3(Component(position, "X"), Component(position, "Y"), Component(position, "Z")),
            new Quaternion(
                Component(orientation, "X"),
                Component(orientation, "Y"),
                Component(orientation, "Z"),
                Component(orientation, "W")));
    }

    static bool PoseAwake(PhysicsActor actor)
    {
        object backend = Member(actor, "_backend");
        object body = Member(actor, "_body");
        MethodInfo awake = backend.GetType().GetMethod("IsBodyAwake")
            ?? throw new InvalidOperationException("IsBodyAwake is missing");
        if (awake.Invoke(backend, new[] { body }) is not bool isAwake)
            throw new InvalidOperationException("IsBodyAwake did not return a bool");
        return isAwake;
    }
}
