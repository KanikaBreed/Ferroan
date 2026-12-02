// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// Padded slope and hill, the hilltest rays, one non-planar cell, and a box
// on the slope. terrainslope and terrainhill are JoltTestCommands.cs 161-220.

using System.Globalization;
using System.Reflection;
using System.Security.Cryptography;
using System.Text;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Region.PhysicsModules.Jolt;
using OpenSim.Region.PhysicsModules.Jolt.Backend;
using OpenSim.Region.PhysicsModules.Jolt.Harness;
using OpenSim.Region.PhysicsModules.SharedBase;
using Num = System.Numerics;

namespace Ferroan.JoltConfigOracle;

static partial class RecordOracle
{
    const int SlopeRegion = 256;
    const float SlopeBase = 10f;
    const float SlopeRise = 0.1f;
    const float HillBase = 20f;
    const float HillAmp = 40f;
    const float HillRadius = 200f;

    static string SlopeText()
    {
        string first = CaptureSlope();
        string second = CaptureSlope();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("slope recording differed between two reads");
        return first;
    }

    static string CaptureSlope()
    {
        var text = new StringBuilder();
        text.Append("format 1\n");
        text.Append("channel harness\n");
        text.Append("scenario slope\n");
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("source_slope JoltTestCommands.cs 161-176\n");
        text.Append("source_hill JoltTestCommands.cs 178-220\n");
        text.Append("source_pad JoltScene.cs 3552-3614\n");
        text.Append("source_height JoltScene.cs 197-210\n");
        text.Append("reads 2\n");
        AppendSlopeField(text);
        AppendSlopeBox(text);
        return text.ToString();
    }

    static void AppendSlopeField(StringBuilder text)
    {
        float[] slope = null;
        float[] hill = null;
        int edge = 0;
        var rays = new List<string>();
        var scenario = new Scenario
        {
            Name = "slope-field",
            DefaultDuration = _ => 1f / 11f,
            Setup = run =>
            {
                if (run.PhysicsScene is not JoltScene scene)
                    throw new InvalidOperationException("slope scene was not Jolt");
                PhysicsActor stay = run.AddPart(
                    PrimitiveBaseShape.CreateBox(),
                    new Vector3(1f, 1f, 1f),
                    new Vector3(40f, 40f, 80f),
                    Quaternion.Identity,
                    false,
                    6201);
                run.Actor = stay;
                run.ActorSize = stay.Size;
                int regionX = (int)Member(scene, "_regionSizeX");
                int regionY = (int)Member(scene, "_regionSizeY");
                if (regionX != SlopeRegion || regionY != SlopeRegion)
                    throw new InvalidOperationException("slope region was not 256");

                float[] slopeMap = new float[regionX * regionY];
                for (int y = 0; y < regionY; y++)
                    for (int x = 0; x < regionX; x++)
                        slopeMap[y * regionX + x] = SlopeSample(x);
                scene.SetTerrain(slopeMap);
                slope = (float[])Member(scene, "_terrainField");
                edge = (int)Member(scene, "_terrainFieldM");
                RequireField(slope, edge, regionX, regionY, SlopeAt);
                // Cast while the slope is installed. The hill replaces it below.
                float axis = CastZ(scene, 50f, 200f);
                float other = CastZ(scene, 200f, 50f);
                if (MathF.Abs(axis - 15f) > 0.05f || MathF.Abs(other - 30f) > 0.05f || axis == other)
                    throw new InvalidOperationException(
                        "slope rays did not track X: " + F(axis) + " " + F(other));
                rays.Add(RayLine(scene, "slope-axis", 50f, 200f, SlopeAt));
                rays.Add(RayLine(scene, "slope-other", 200f, 50f, SlopeAt));

                float[] hillMap = new float[regionX * regionY];
                for (int y = 0; y < regionY; y++)
                    for (int x = 0; x < regionX; x++)
                        hillMap[y * regionX + x] = HillSample(x, y);
                scene.SetTerrain(hillMap);
                hill = (float[])Member(scene, "_terrainField");
                RequireField(hill, edge, regionX, regionY, HillAt);
                float east = CastZ(scene, 178f, 128f);
                float north = CastZ(scene, 128f, 178f);
                float formulaEast = HillAt(178f, 128f);
                // The closed form is symmetric. The cooked hits differ by the
                // heightfield triangulation; a transpose would miss by metres.
                if (MathF.Abs(east - north) > 0.01f || MathF.Abs(east - formulaEast) > 0.05f)
                    throw new InvalidOperationException(
                        "hill +X and +Y rays differ: " + F(east) + " " + F(north));

                rays.Add(RayLine(scene, "hill-peak", 128f, 128f, HillAt));
                rays.Add(RayLine(scene, "hill-east", 178f, 128f, HillAt));
                rays.Add(RayLine(scene, "hill-north", 128f, 178f, HillAt));
                rays.Add(RayLine(scene, "hill-mid", 200f, 200f, HillAt));
                rays.Add(RayLine(scene, "hill-edge", 255.5f, 255.5f, HillAt));
                rays.Add(RayLine(scene, "hill-last", 255f, 255f, HillAt));
                rays.Add(RayLine(scene, "hill-corner", 10f, 10f, HillAt));
                rays.Add(OffgridLine(scene));
            },
        };
        Harness.Run(scenario, new HarnessOptions
        {
            RateHz = 11.0,
            PhysicsRateHz = 0.0,
            Duration = 1f / 11f,
            WarmUpStep = false,
        });
        if (slope == null || hill == null || edge != SlopeRegion + 1)
            throw new InvalidOperationException("slope field was not stored");
        text.Append("slope\n");
        text.Append("formula z = 10 + x * 0.1\n");
        text.Append("edge ").Append(edge.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("sha256 ").Append(FieldSha256(slope)).Append('\n');
        text.Append("exact 1\n");
        AppendStored(text, slope, edge, 0, 0);
        AppendStored(text, slope, edge, 255, 0);
        AppendStored(text, slope, edge, 256, 0);
        AppendStored(text, slope, edge, 0, 256);
        AppendStored(text, slope, edge, 256, 256);
        text.Append("hill\n");
        text.Append("formula z = 20 + 40 * max(0, 1 - dist((x,y),(128,128)) / 200)\n");
        text.Append("sha256 ").Append(FieldSha256(hill)).Append('\n');
        text.Append("exact 1\n");
        AppendStored(text, hill, edge, 128, 128);
        AppendStored(text, hill, edge, 255, 255);
        AppendStored(text, hill, edge, 256, 256);
        AppendStored(text, hill, edge, 0, 0);
        foreach (string line in rays)
            text.Append(line).Append('\n');
    }

    static void AppendSlopeBox(StringBuilder text)
    {
        const float x = 80f;
        const float y = 128f;
        float ground = SlopeSample(80);
        var scenario = new Scenario
        {
            Name = "slope-box",
            DefaultDuration = _ => 6f,
            Setup = run =>
            {
                if (run.PhysicsScene is not JoltScene scene)
                    throw new InvalidOperationException("slope box scene was not Jolt");
                int region = (int)Member(scene, "_regionSizeX");
                float[] map = new float[region * region];
                for (int gy = 0; gy < region; gy++)
                    for (int gx = 0; gx < region; gx++)
                        map[gy * region + gx] = SlopeSample(gx);
                scene.SetTerrain(map);
                var size = new Vector3(0.5f, 0.5f, 0.5f);
                PhysicsActor box = run.AddPart(
                    PrimitiveBaseShape.CreateBox(),
                    size,
                    new Vector3(x, y, ground + 1f + size.Z * 0.5f),
                    Quaternion.Identity,
                    true,
                    6202);
                // Wood, the prim default SceneObjectPart gives a new prim.
                box.Friction = 0.6f;
                box.Restitution = 0.5f;
                run.Actor = box;
                run.ActorSize = size;
            },
        };
        RunResult result = Harness.Run(scenario, new HarnessOptions
        {
            RateHz = 11.0,
            PhysicsRateHz = 0.0,
            Duration = 6f,
            WarmUpStep = false,
        });
        if (result.Samples.Count < 11)
            throw new InvalidOperationException("slope box produced too few samples");
        Sample end = result.Samples[result.Samples.Count - 1];
        if (end.Velocity.Length() > 0.05f)
            throw new InvalidOperationException("slope box was still moving " + F(end.Velocity.Length()));
        // The box scene is gone. Cook the same map again and cast under the settled centre.
        float cooked = CookedRay(SlopeMap(), end.Position.X, end.Position.Y);
        float formula = SlopeAt(end.Position.X, end.Position.Y);
        float gap = end.Position.Z - 0.25f - cooked;
        text.Append("box\n");
        text.Append("size ").Append(F(0.5f)).Append('\n');
        text.Append("rise ").Append(F(SlopeRise)).Append('\n');
        text.Append("friction ").Append(F(0.6f)).Append('\n');
        text.Append("restitution ").Append(F(0.5f)).Append('\n');
        text.Append("x ").Append(F(x)).Append('\n');
        text.Append("y ").Append(F(y)).Append('\n');
        text.Append("samples ").Append(result.Samples.Count.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("end_pos ").Append(F(end.Position.X)).Append(' ').Append(F(end.Position.Y)).Append(' ').Append(F(end.Position.Z)).Append('\n');
        text.Append("end_vel ").Append(F(end.Velocity.X)).Append(' ').Append(F(end.Velocity.Y)).Append(' ').Append(F(end.Velocity.Z)).Append('\n');
        text.Append("end_active ").Append(end.Active.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("ray ").Append(F(cooked)).Append('\n');
        text.Append("bottom_gap ").Append(F(gap)).Append('\n');
        text.Append("formula ").Append(F(formula)).Append('\n');
    }

    static float[] SlopeMap()
    {
        var map = new float[SlopeRegion * SlopeRegion];
        for (int y = 0; y < SlopeRegion; y++)
            for (int x = 0; x < SlopeRegion; x++)
                map[y * SlopeRegion + x] = SlopeSample(x);
        return map;
    }

    static float CookedRay(float[] map, float x, float y)
    {
        float hitZ = float.NaN;
        var scenario = new Scenario
        {
            Name = "slope-ray",
            DefaultDuration = _ => 1f / 11f,
            Setup = run =>
            {
                if (run.PhysicsScene is not JoltScene scene)
                    throw new InvalidOperationException("slope ray scene was not Jolt");
                PhysicsActor stay = run.AddPart(
                    PrimitiveBaseShape.CreateBox(),
                    new Vector3(1f, 1f, 1f),
                    new Vector3(20f, 20f, 80f),
                    Quaternion.Identity,
                    false,
                    6203);
                run.Actor = stay;
                run.ActorSize = stay.Size;
                scene.SetTerrain(map);
                hitZ = CastZ(scene, x, y);
            },
        };
        Harness.Run(scenario, new HarnessOptions
        {
            RateHz = 11.0,
            PhysicsRateHz = 0.0,
            Duration = 1f / 11f,
            WarmUpStep = false,
        });
        if (float.IsNaN(hitZ))
            throw new InvalidOperationException("slope box ray missed");
        return hitZ;
    }

    static float SlopeSample(int x) => SlopeBase + x * SlopeRise;

    static float SlopeAt(float x, float y)
    {
        if (y < 0f)
            throw new InvalidOperationException("slope y");
        return SlopeBase + x * SlopeRise;
    }

    static float HillSample(int x, int y) => HillAt(x, y);

    static float HillAt(float x, float y)
    {
        float dx = x - SlopeRegion / 2f;
        float dy = y - SlopeRegion / 2f;
        float d = (float)Math.Sqrt(dx * dx + dy * dy);
        return HillBase + HillAmp * Math.Max(0f, 1f - d / HillRadius);
    }

    static void RequireField(float[] field, int edge, int width, int height, Func<float, float, float> at)
    {
        if (field == null || edge != Math.Max(width, height) + 1 || field.Length != edge * edge)
            throw new InvalidOperationException("padded field was not the (N+1) square");
        for (int y = 0; y < edge; y++)
        {
            int srcY = Math.Min(y, height - 1);
            for (int x = 0; x < edge; x++)
            {
                int srcX = Math.Min(x, width - 1);
                float expect = at(srcX, srcY);
                if (field[y * edge + x] != expect)
                    throw new InvalidOperationException("padded sample changed at " + x + " " + y);
            }
        }
    }

    static string RayLine(JoltScene scene, string name, float x, float y, Func<float, float, float> at)
    {
        float expect = at(x, y);
        float hit = CastZ(scene, x, y);
        return "ray " + name + " " + F(x) + " " + F(y) + " " + F(expect) + " " + F(hit);
    }

    static string OffgridLine(JoltScene scene)
    {
        MethodInfo height = typeof(JoltScene).GetMethod("TerrainHeightAt", Inst)
            ?? throw new InvalidOperationException("TerrainHeightAt is missing");
        float[] xs = { 140.3f, 150.25f, 160.7f, 170.2f, 180.8f };
        float[] ys = { 150.7f, 140.75f, 155.2f, 165.8f, 145.4f };
        for (int i = 0; i < xs.Length; i++)
        {
            object raw = height.Invoke(scene, new object[] { xs[i], ys[i] });
            if (raw is not float bilinear)
                throw new InvalidOperationException("TerrainHeightAt did not return a float");
            float hit;
            try
            {
                hit = CastZ(scene, xs[i], ys[i]);
            }
            catch (InvalidOperationException)
            {
                continue;
            }
            if (hit != bilinear)
            {
                return "offgrid " + F(xs[i]) + " " + F(ys[i]) + " " + F(bilinear) + " " + F(hit) + " 1";
            }
        }
        throw new InvalidOperationException("no hill cell differed from TerrainHeightAt");
    }

    static float CastZ(JoltScene scene, float x, float y)
    {
        if (Member(scene, "_backend") is not IPhysicsBackend backend)
            throw new InvalidOperationException("slope backend is missing");
        bool hit = backend.RayCast(
            new Num.Vector3(x, y, 5000f),
            new Num.Vector3(0f, 0f, -1f),
            10000f,
            QueryFilter.Terrain,
            out RayHit ray);
        if (!hit)
            throw new InvalidOperationException("ray missed at " + x.ToString(CultureInfo.InvariantCulture) + " " + y.ToString(CultureInfo.InvariantCulture));
        return ray.Point.Z;
    }

    static void AppendStored(StringBuilder text, float[] field, int edge, int x, int y)
    {
        text.Append("sample ").Append(x.ToString(CultureInfo.InvariantCulture)).Append(' ')
            .Append(y.ToString(CultureInfo.InvariantCulture)).Append(' ')
            .Append(F(field[y * edge + x])).Append('\n');
    }

    static string FieldSha256(float[] field)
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
