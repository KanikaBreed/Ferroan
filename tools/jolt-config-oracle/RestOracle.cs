// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// Rest through sleep, the lift, and the wake for rest-ground and rest-platform
// (RestingContactAndBounceTests.cs 62-78 and 93-112). The same scene then
// stores an integer-metre heightfield and a cooked ray on a non-planar cell.
// TerrainHeightAt is recorded and is not the off-grid height.

using System.Globalization;
using System.Reflection;
using Num = System.Numerics;
using System.Security.Cryptography;
using System.Text;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Region.PhysicsModules.Jolt;
using OpenSim.Region.PhysicsModules.SharedBase;
using OpenSim.Region.PhysicsModules.Jolt.Backend;
using OpenSim.Region.PhysicsModules.Jolt.Harness;

namespace Ferroan.JoltConfigOracle;

static partial class RecordOracle
{
    const float RestMarginSeconds = 1f;
    const int RestRegion = 256;

    static string RestText()
    {
        string first = CaptureRest();
        string second = CaptureRest();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("rest recording differed between two reads");
        return first;
    }

    static string CaptureRest()
    {
        var text = new StringBuilder();
        text.Append("format 1\n");
        text.Append("channel harness\n");
        text.Append("scenario rest\n");
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("source_ground RestingContactAndBounceTests.cs 93-112\n");
        text.Append("source_platform RestingContactAndBounceTests.cs 62-78\n");
        text.Append("source_height JoltScene.cs 197-210\n");
        text.Append("source_pad JoltScene.cs 3552-3614\n");
        text.Append("source_ray JoltScene.cs 708-720\n");
        text.Append("lift_s ").Append(F(ContactScenarios.LiftAt)).Append('\n');
        text.Append("margin_s ").Append(F(RestMarginSeconds)).Append('\n');
        text.Append("heartbeat ").Append(F((float)(1.0 / 11.0))).Append('\n');
        text.Append("rate_hz 11\n");
        text.Append("physics_rate_hz 0\n");
        text.Append("reads 2\n");
        AppendRestCase(text, "ground", "rest-ground", false);
        AppendRestCase(text, "platform", "rest-platform", true);
        AppendField(text);
        return text.ToString();
    }

    static void AppendRestCase(StringBuilder text, string name, string scenario, bool east)
    {
        var options = new HarnessOptions { RateHz = 11.0, PhysicsRateHz = 0.0 };
        RunResult result = Harness.Run(Harness.Find(scenario), options);
        if (result.PhysicsRateHz != 0)
            throw new InvalidOperationException(name + " physics rate was " + result.PhysicsRateHz.ToString("R", CultureInfo.InvariantCulture));
        HarnessPart box = null;
        foreach (HarnessPart part in result.Parts)
        {
            if (part.Name == "box")
                box = part;
        }
        if (box == null)
            throw new InvalidOperationException(name + " created no box");
        if (double.IsNaN(box.SleptAt))
            throw new InvalidOperationException(name + " never slept");
        if (!(box.SleptAt < ContactScenarios.LiftAt - RestMarginSeconds))
            throw new InvalidOperationException(
                name + " slept at " + box.SleptAt.ToString("R", CultureInfo.InvariantCulture)
                + " which is not a second before the lift");

        double dt = 1.0 / 11.0;
        int sleepIndex = HeartbeatIndex(box.SleptAt, dt, name + " sleep");
        int liftIndex = 0;
        while (!(liftIndex * dt >= ContactScenarios.LiftAt - 1e-9))
            liftIndex++;
        if (sleepIndex >= liftIndex)
            throw new InvalidOperationException(name + " sleep index is not before the lift");

        int sleepSample = -1;
        for (int i = 0; i < result.Samples.Count; i++)
        {
            if (Math.Abs(result.Samples[i].T - box.SleptAt) <= 1e-9)
            {
                sleepSample = i;
                break;
            }
        }
        if (sleepSample < 0)
            throw new InvalidOperationException(name + " has no sample at the sleep time");
        if (result.Samples[sleepSample].Active != 0)
            throw new InvalidOperationException(name + " was awake on the sleep sample");
        if (liftIndex <= 0 || liftIndex >= result.Samples.Count)
            throw new InvalidOperationException(name + " lift index is outside the run");
        if (result.Samples[liftIndex - 1].Active != 0)
            throw new InvalidOperationException(name + " was awake on the tick before the lift");

        int wakeIndex = -1;
        for (int i = liftIndex; i < result.Samples.Count; i++)
        {
            if (result.Samples[i].Active > 0)
            {
                wakeIndex = i;
                break;
            }
        }
        if (wakeIndex < 0)
            throw new InvalidOperationException(name + " did not wake after the lift");
        Sample wake = result.Samples[wakeIndex];
        if (east)
        {
            if (!(wake.Velocity.X > 1f))
                throw new InvalidOperationException(name + " was not thrown east");
        }
        else if (!(wake.Velocity.Z > 1f))
        {
            throw new InvalidOperationException(name + " was not thrown up");
        }

        Sample slept = result.Samples[sleepSample];
        float restZ = Course.Ground + ContactScenarios.BoxSize.Z * 0.5f;
        if (east)
            restZ += ContactScenarios.PlatformHeight;
        text.Append("case ").Append(name).Append('\n');
        text.Append("slept_at ").Append(D(box.SleptAt)).Append('\n');
        text.Append("sleep_index ").Append(sleepIndex.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("lift_index ").Append(liftIndex.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("wake_index ").Append(wakeIndex.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("sleep_sample ").Append(sleepSample.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("active_at_sleep ").Append(slept.Active.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("active_at_wake ").Append(wake.Active.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("asleep_before_deadline 1\n");
        text.Append("rest_z ").Append(F(restZ)).Append('\n');
        text.Append("sleep_pos ").Append(F(slept.Position.X)).Append(' ').Append(F(slept.Position.Y)).Append(' ').Append(F(slept.Position.Z)).Append('\n');
        text.Append("sleep_vel ").Append(F(slept.Velocity.X)).Append(' ').Append(F(slept.Velocity.Y)).Append(' ').Append(F(slept.Velocity.Z)).Append('\n');
        text.Append("wake_pos ").Append(F(wake.Position.X)).Append(' ').Append(F(wake.Position.Y)).Append(' ').Append(F(wake.Position.Z)).Append('\n');
        text.Append("wake_vel ").Append(F(wake.Velocity.X)).Append(' ').Append(F(wake.Velocity.Y)).Append(' ').Append(F(wake.Velocity.Z)).Append('\n');
    }

    static int HeartbeatIndex(double time, double dt, string label)
    {
        double k = time / dt;
        double rounded = Math.Round(k);
        if (Math.Abs(k - rounded) > 1e-6)
            throw new InvalidOperationException(label + " was not a heartbeat");
        return (int)rounded;
    }

    static void AppendField(StringBuilder text)
    {
        float[] stored = null;
        int edge = 0;
        float bilinear = 0f;
        float rayZ = 0f;
        float rayX = 0f;
        float rayY = 0f;
        var scenario = new Scenario
        {
            Name = "rest-field",
            DefaultDuration = _ => 1f / 11f,
            Setup = run =>
            {
                if (run.PhysicsScene is not JoltScene scene)
                    throw new InvalidOperationException("rest field scene was not Jolt");
                PhysicsActor stay = run.AddPart(
                    PrimitiveBaseShape.CreateBox(),
                    new Vector3(1f, 1f, 1f),
                    new Vector3(40f, 40f, 40f),
                    Quaternion.Identity,
                    false,
                    6101);
                run.Actor = stay;
                run.ActorSize = stay.Size;
                int regionX = (int)Member(scene, "_regionSizeX");
                int regionY = (int)Member(scene, "_regionSizeY");
                if (regionX != RestRegion || regionY != RestRegion)
                    throw new InvalidOperationException("rest field region was " + regionX.ToString(CultureInfo.InvariantCulture));
                float[] map = IntegerMap(regionX, regionY);
                scene.SetTerrain(map);
                stored = (float[])Member(scene, "_terrainField");
                edge = (int)Member(scene, "_terrainFieldM");
                RequireIntegerField(stored, edge, regionX, regionY);

                float[] offgrid = new float[regionX * regionY];
                for (int i = 0; i < offgrid.Length; i++)
                    offgrid[i] = Course.Ground;
                offgrid[10 * regionX + 10] = 0f;
                offgrid[10 * regionX + 11] = 0f;
                offgrid[11 * regionX + 10] = 0f;
                offgrid[11 * regionX + 11] = 4f;
                scene.SetTerrain(offgrid);
                (rayX, rayY, bilinear, rayZ) = OffgridRay(scene);
            },
        };
        var options = new HarnessOptions
        {
            RateHz = 11.0,
            PhysicsRateHz = 0.0,
            Duration = 1f / 11f,
            WarmUpStep = false,
        };
        Harness.Run(scenario, options);
        if (stored == null || edge < 2)
            throw new InvalidOperationException("rest field was not stored");
        if (bilinear == rayZ)
            throw new InvalidOperationException("off-grid ray matched TerrainHeightAt");

        text.Append("pad\n");
        text.Append("region ").Append(RestRegion.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("edge ").Append(edge.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("samples ").Append(stored.Length.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("formula (x % 7) + 3 * (y % 5)\n");
        text.Append("sha256 ").Append(FieldSha(stored)).Append('\n');
        text.Append("integer_exact 1\n");
        AppendSample(text, stored, edge, 0, 0);
        AppendSample(text, stored, edge, 255, 0);
        AppendSample(text, stored, edge, 256, 0);
        AppendSample(text, stored, edge, 0, 255);
        AppendSample(text, stored, edge, 0, 256);
        AppendSample(text, stored, edge, 255, 255);
        AppendSample(text, stored, edge, 256, 256);
        AppendSample(text, stored, edge, 10, 20);
        text.Append("offgrid\n");
        text.Append("x ").Append(F(rayX)).Append('\n');
        text.Append("y ").Append(F(rayY)).Append('\n');
        text.Append("bilinear ").Append(F(bilinear)).Append('\n');
        text.Append("ray ").Append(F(rayZ)).Append('\n');
        text.Append("differ 1\n");
    }

    static float[] IntegerMap(int width, int height)
    {
        var map = new float[width * height];
        for (int y = 0; y < height; y++)
        {
            for (int x = 0; x < width; x++)
                map[y * width + x] = (x % 7) + 3 * (y % 5);
        }
        return map;
    }

    static void RequireIntegerField(float[] field, int edge, int width, int height)
    {
        int expectEdge = Math.Max(width, height) + 1;
        if (edge != expectEdge || field == null || field.Length != edge * edge)
            throw new InvalidOperationException("padded field was not the (N+1) square");
        for (int y = 0; y < edge; y++)
        {
            int srcY = Math.Min(y, height - 1);
            for (int x = 0; x < edge; x++)
            {
                int srcX = Math.Min(x, width - 1);
                float expect = (srcX % 7) + 3 * (srcY % 5);
                if (field[y * edge + x] != expect)
                    throw new InvalidOperationException(
                        "integer sample changed at " + x.ToString(CultureInfo.InvariantCulture)
                        + " " + y.ToString(CultureInfo.InvariantCulture));
            }
        }
    }

    static (float X, float Y, float Bilinear, float Ray) OffgridRay(JoltScene scene)
    {
        MethodInfo height = typeof(JoltScene).GetMethod("TerrainHeightAt", Inst)
            ?? throw new InvalidOperationException("TerrainHeightAt is missing");
        if (Member(scene, "_backend") is not IPhysicsBackend backend)
            throw new InvalidOperationException("terrain backend is missing");
        float[] xs = { 10.5f, 10.25f, 10.75f, 10.2f, 10.8f };
        float[] ys = { 10.5f, 10.75f, 10.25f, 10.8f, 10.2f };
        for (int i = 0; i < xs.Length; i++)
        {
            object raw = height.Invoke(scene, new object[] { xs[i], ys[i] });
            if (raw is not float bilinear)
                throw new InvalidOperationException("TerrainHeightAt did not return a float");
            bool hit = backend.RayCast(
                new Num.Vector3(xs[i], ys[i], 5000f),
                new Num.Vector3(0f, 0f, -1f),
                10000f,
                QueryFilter.Terrain,
                out RayHit ray);
            if (!hit)
                continue;
            if (ray.Point.Z != bilinear)
                return (xs[i], ys[i], bilinear, ray.Point.Z);
        }
        throw new InvalidOperationException("no off-grid ray differed from TerrainHeightAt");
    }

    static void AppendSample(StringBuilder text, float[] field, int edge, int x, int y)
    {
        text.Append("sample ").Append(x.ToString(CultureInfo.InvariantCulture)).Append(' ')
            .Append(y.ToString(CultureInfo.InvariantCulture)).Append(' ')
            .Append(F(field[y * edge + x])).Append('\n');
    }

    static string FieldSha(float[] field)
    {
        var bytes = new byte[field.Length * sizeof(float)];
        for (int i = 0; i < field.Length; i++)
        {
            byte[] le = BitConverter.GetBytes(field[i]);
            if (!BitConverter.IsLittleEndian)
                Array.Reverse(le);
            Buffer.BlockCopy(le, 0, bytes, i * sizeof(float), sizeof(float));
        }
        return Convert.ToHexString(SHA256.HashData(bytes));
    }
}
