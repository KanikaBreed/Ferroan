// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// Region [Jolt] Gravity and MaxBodies on the harness scene (JoltConfig.cs
// 206, 212, 419, 424; JoltPhysicsBackend.cs 1007, 1499, 2131-2138). One 1 m
// box drops from 30.5 m onto a level 25 m field at 45 Hz under Gravity 0 and
// Gravity -3.5, long enough for the -3.5 box to land and rebound through the
// contact law. A MaxBodies 2 table then takes the terrain and three boxes.

using System.Globalization;
using System.Text;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Region.PhysicsModules.Jolt;
using OpenSim.Region.PhysicsModules.SharedBase;
using OpenSim.Region.PhysicsModules.Jolt.Harness;

namespace Ferroan.JoltConfigOracle;

static partial class RecordOracle
{
    const float SettingsField = 25f;
    const float SettingsStartZ = 30.5f;
    const int SettingsBeats = 26;
    const int CapacityTable = 2;

    static string SettingsText()
    {
        string first = CaptureSettings();
        string second = CaptureSettings();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("scene settings differed between two reads");
        return first;
    }

    static string CaptureSettings()
    {
        var text = new StringBuilder();
        text.Append("format 1\n");
        text.Append("channel harness\n");
        text.Append("scenario scene-settings\n");
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("source_config JoltConfig.cs 206 212 419 424\n");
        text.Append("source_gravity JoltPhysicsBackend.cs 1007 1499\n");
        text.Append("source_refusal JoltPhysicsBackend.cs 2131-2138\n");
        text.Append("rate_hz 11\n");
        text.Append("physics_rate_hz 45\n");
        text.Append("field_z ").Append(F(SettingsField)).Append('\n');
        text.Append("start_z ").Append(F(SettingsStartZ)).Append('\n');
        text.Append("reads 2\n");
        AppendGravityCase(text, "still", "0", 2);
        AppendGravityCase(text, "low", "-3.5", SettingsBeats);
        AppendCapacityCase(text);
        return text.ToString();
    }

    static void AppendGravityCase(StringBuilder text, string name, string gravity, int beats)
    {
        float gravityZ = float.NaN;
        PhysicsActor box = null;
        var lines = new List<string>();

        void Snap(int beat)
        {
            Vector3 pos = box.Position;
            Vector3 vel = box.Velocity;
            lines.Add("beat " + beat.ToString(CultureInfo.InvariantCulture)
                + " px " + F(pos.X) + " py " + F(pos.Y) + " pz " + F(pos.Z)
                + " vx " + F(vel.X) + " vy " + F(vel.Y) + " vz " + F(vel.Z));
        }

        var scenario = new Scenario
        {
            Name = "settings-" + name,
            DefaultDuration = _ => (beats + 1) / 11f,
            Setup = run =>
            {
                if (run.PhysicsScene is not JoltScene scene)
                    throw new InvalidOperationException(name + " scene was not Jolt");
                SetLevelField(scene);
                gravityZ = Component(Member(scene, "DefaultGravity"), "Z");
                box = run.AddPart(PrimitiveBaseShape.CreateBox(), new Vector3(1f, 1f, 1f),
                    new Vector3(128f, 128f, SettingsStartZ), Quaternion.Identity, true, 7501);
                run.Actor = box;
                run.ActorSize = new Vector3(1f, 1f, 1f);
                Snap(0);
            },
            Input = run =>
            {
                if (run.Heartbeats >= 1 && run.Heartbeats <= beats)
                    Snap(run.Heartbeats);
            },
        };
        var options = new HarnessOptions
        {
            RateHz = 11.0,
            PhysicsRateHz = 45.0,
            Duration = (beats + 1) / 11f,
            WarmUpStep = false,
        };
        options.Jolt["Gravity"] = gravity;
        RunResult result = Harness.Run(scenario, options);
        if (result.PhysicsRateHz != 45)
            throw new InvalidOperationException(name + " physics rate was not 45");
        if (lines.Count != beats + 1)
            throw new InvalidOperationException(name + " snaps were " + lines.Count.ToString(CultureInfo.InvariantCulture));
        if (gravityZ != float.Parse(gravity, CultureInfo.InvariantCulture))
            throw new InvalidOperationException(name + " gravity was " + F(gravityZ));
        text.Append("case ").Append(name).Append('\n');
        text.Append("gravity_z ").Append(F(gravityZ)).Append('\n');
        LineCount(text, "beats", beats);
        foreach (string line in lines)
            text.Append(line).Append('\n');
    }

    // Terrain first, then three physical boxes. Pin9 counts the terrain as a
    // body, so a two-body table stores one box and refuses the other two.
    // Box heights are read at heartbeat 1, after one simulate.
    static void AppendCapacityCase(StringBuilder text)
    {
        var boxes = new List<PhysicsActor>();
        var counts = new List<string>();
        var beatOne = new List<float>();

        void Count(string when, Run run)
        {
            var stats = run.Capacity;
            counts.Add(when + " live " + stats.LiveBodyCount.ToString(CultureInfo.InvariantCulture)
                + " failures " + stats.BodyCreateFailures.ToString(CultureInfo.InvariantCulture)
                + " missing " + (stats.TerrainBodyMissing ? "true" : "false"));
        }

        var scenario = new Scenario
        {
            Name = "settings-capacity",
            DefaultDuration = _ => 2f / 11f,
            Setup = run =>
            {
                if (run.PhysicsScene is not JoltScene scene)
                    throw new InvalidOperationException("capacity scene was not Jolt");
                SetLevelField(scene);
                Count("terrain", run);
                for (int i = 0; i < 3; i++)
                {
                    boxes.Add(run.AddPart(PrimitiveBaseShape.CreateBox(), new Vector3(1f, 1f, 1f),
                        new Vector3(64f + 32f * i, 128f, SettingsStartZ), Quaternion.Identity, true, (uint)(7601 + i)));
                }
                run.Actor = boxes[0];
                run.ActorSize = new Vector3(1f, 1f, 1f);
                Count("boxes", run);
            },
            Input = run =>
            {
                if (run.Heartbeats == 1)
                {
                    Count("beat1", run);
                    foreach (PhysicsActor box in boxes)
                        beatOne.Add(box.Position.Z);
                }
            },
        };
        var options = new HarnessOptions
        {
            RateHz = 11.0,
            PhysicsRateHz = 45.0,
            Duration = 2f / 11f,
            WarmUpStep = false,
        };
        options.Jolt["MaxBodies"] = CapacityTable.ToString(CultureInfo.InvariantCulture);
        Harness.Run(scenario, options);
        if (counts.Count != 3 || beatOne.Count != boxes.Count)
            throw new InvalidOperationException("capacity counts were " + counts.Count.ToString(CultureInfo.InvariantCulture));
        text.Append("case capacity\n");
        LineCount(text, "max_bodies", CapacityTable);
        foreach (string line in counts)
            text.Append(line).Append('\n');
        for (int i = 0; i < boxes.Count; i++)
        {
            float z = beatOne[i];
            text.Append("box ").Append(i.ToString(CultureInfo.InvariantCulture))
                .Append(" moved ").Append(z < SettingsStartZ ? "true" : "false")
                .Append(" pz ").Append(F(z)).Append('\n');
        }
    }

    static void SetLevelField(JoltScene scene)
    {
        int region = (int)Member(scene, "_regionSizeX");
        float[] map = new float[region * region];
        for (int i = 0; i < map.Length; i++)
            map[i] = SettingsField;
        scene.SetTerrain(map);
    }
}
