// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// Three physical boxes under the gravity law, before they meet the ground.
// Buoyancy 0.977 is stored as 1 (HalcyonBasicForces.LegacyBuoyancy). The
// factor is (1 - stored) (JoltPrim.ScriptGravityFactor). Water is not used.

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
    const float FallingField = 10f;
    const float FallingStartZ = 40f;
    const int FallingBeats = 45;

    static string FallingText()
    {
        string first = CaptureFalling();
        string second = CaptureFalling();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("falling recording differed between two reads");
        return first;
    }

    static string CaptureFalling()
    {
        var snaps = new List<string>();
        float gravityZ = float.NaN;
        float damping = float.NaN;
        float heartbeat = float.NaN;
        int collisionSteps = -1;
        var boxes = new List<(string Name, float Input, PhysicsActor Actor, Vector3 Start)>();

        void Snap(int step)
        {
            foreach ((string name, float input, PhysicsActor actor, Vector3 start) in boxes)
            {
                Vector3 pos = actor.Position;
                Vector3 vel = actor.Velocity;
                snaps.Add(
                    "box " + name
                    + " step " + step.ToString(CultureInfo.InvariantCulture)
                    + " input " + F(input)
                    + " stored " + F(actor.Buoyancy)
                    + " sx " + F(start.X) + " sy " + F(start.Y) + " sz " + F(start.Z)
                    + " px " + F(pos.X) + " py " + F(pos.Y) + " pz " + F(pos.Z)
                    + " vx " + F(vel.X) + " vy " + F(vel.Y) + " vz " + F(vel.Z));
            }
        }

        var scenario = new Scenario
        {
            Name = "falling",
            DefaultDuration = _ => (FallingBeats + 1) / 11f,
            Setup = run =>
            {
                if (run.PhysicsScene is not JoltScene scene)
                    throw new InvalidOperationException("falling scene was not Jolt");
                int region = (int)Member(scene, "_regionSizeX");
                float[] map = new float[region * region];
                for (int i = 0; i < map.Length; i++)
                    map[i] = FallingField;
                scene.SetTerrain(map);
                object gravity = Member(scene, "DefaultGravity");
                gravityZ = Component(gravity, "Z");
                damping = (float)Member(scene, "PrimLinearDamping");
                collisionSteps = (int)Member(scene, "CollisionSteps");
                heartbeat = (float)run.Dt;
                PrimitiveBaseShape shape = PrimitiveBaseShape.CreateBox();
                var size = new Vector3(1f, 1f, 1f);
                boxes.Add(AddFalling(run, shape, size, "full", 0f, 40f, 7401));
                boxes.Add(AddFalling(run, shape, size, "half", 0.5f, 96f, 7402));
                boxes.Add(AddFalling(run, shape, size, "seam", 0.977f, 160f, 7403));
                run.Actor = boxes[0].Actor;
                run.ActorSize = size;
                Snap(0);
            },
            Input = run =>
            {
                if (run.Heartbeats is 1 or 2 || run.Heartbeats == FallingBeats)
                    Snap(run.Heartbeats);
            },
        };
        RunResult result = Harness.Run(scenario, new HarnessOptions
        {
            RateHz = 11.0,
            PhysicsRateHz = 0.0,
            Duration = (FallingBeats + 1) / 11f,
            WarmUpStep = false,
        });
        if (result.PhysicsRateHz != 0)
            throw new InvalidOperationException("falling physics rate was not 0");
        if (snaps.Count != 12)
            throw new InvalidOperationException("falling snaps were " + snaps.Count.ToString(CultureInfo.InvariantCulture));
        RequireFalling(snaps, gravityZ);

        var text = new StringBuilder();
        text.Append("format 1\n");
        text.Append("channel harness\n");
        text.Append("scenario falling\n");
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("source_buoyancy JoltPrim.cs 1784-1819\n");
        text.Append("source_legacy HalcyonBasicForces.cs 100-104\n");
        text.Append("rate_hz 11\n");
        text.Append("physics_rate_hz 0\n");
        text.Append("reads 2\n");
        text.Append("beats 0 1 2 45\n");
        text.Append("collision_steps ").Append(collisionSteps.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("gravity_z ").Append(F(gravityZ)).Append('\n');
        text.Append("linear_damping ").Append(F(damping)).Append('\n');
        text.Append("heartbeat ").Append(F(heartbeat)).Append('\n');
        text.Append("field_z ").Append(F(FallingField)).Append('\n');
        text.Append('\n');
        foreach (string line in snaps)
            text.Append(line).Append('\n');
        return text.ToString();
    }

    static (string Name, float Input, PhysicsActor Actor, Vector3 Start) AddFalling(
        Run run, PrimitiveBaseShape shape, Vector3 size, string name, float buoyancy, float x, uint localId)
    {
        var start = new Vector3(x, 64f, FallingStartZ);
        PhysicsActor actor = run.AddPart(shape, size, start, Quaternion.Identity, true, localId);
        actor.Buoyancy = buoyancy;
        if (name == "seam" && actor.Buoyancy != 1f)
            throw new InvalidOperationException("0.977 was stored as " + F(actor.Buoyancy));
        if (name == "half" && actor.Buoyancy != 0.5f)
            throw new InvalidOperationException("0.5 was stored as " + F(actor.Buoyancy));
        if (name == "full" && actor.Buoyancy != 0f)
            throw new InvalidOperationException("0 was stored as " + F(actor.Buoyancy));
        return (name, buoyancy, actor, start);
    }

    static void RequireFalling(List<string> snaps, float gravityZ)
    {
        if (!float.IsFinite(gravityZ) || gravityZ >= 0f)
            throw new InvalidOperationException("falling gravity was " + F(gravityZ));
        foreach (string line in snaps)
        {
            if (!line.Contains(" step 2 ", StringComparison.Ordinal))
                continue;
            float z = Bits(Token(line, "pz"));
            if (z < FallingField + 5f)
                throw new InvalidOperationException("falling sample met the ground: " + line);
        }
    }

    static string Token(string line, string key)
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

    static float Bits(string hex)
        => BitConverter.Int32BitsToSingle(int.Parse(hex, NumberStyles.HexNumber, CultureInfo.InvariantCulture));
}
