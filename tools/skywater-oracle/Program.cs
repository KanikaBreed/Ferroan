// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

using System.Diagnostics;
using System.Reflection;
using System.Text.Json;
using OpenMetaverse;
using OpenMetaverse.StructuredData;
using OpenSim.Framework;

namespace Ferroan.SkyWaterOracle;

/// <summary>
/// What the pinned <c>SkyData</c> and <c>WaterData</c> do, recorded for
/// <c>crates/ferroan-scene/src/sky.rs</c> and <c>water.rs</c> (Q569a, P5.80a).
///
/// <para>
/// Everything here is the pin's own code at the revision in
/// <c>docs/REFERENCES.md</c>: <c>Source/OpenSim.Framework/ViewerSky.cs</c>
/// 33-463, <c>ViewerWater.cs</c> 33-150, the four <c>ViewerEnvironment</c>
/// statics the WindLight forms call (131-164, 166-210) and
/// <c>Util.AddToGatheredIds</c> (3704-3709). Nothing is recomputed here.
/// </para>
///
/// <para>
/// The revision is bound to the sources instead of passed through:
/// <see cref="ReferenceMismatch"/> requires the <c>--revision</c> argument, the
/// pin <c>docs/REFERENCES.md</c> records and the <c>HEAD</c> of the checkout
/// <c>FerroanRef</c> names — the root baked into this assembly at build time —
/// to be one and the same revision, and the root to be absolute.
/// </para>
///
/// <para>
/// The fixture has two halves. <c>frames</c> records six sky frames and two
/// water frames: every field the pin holds, the notation its <c>ToOSD</c> and
/// <c>ToWLOSD</c> write, and the ids <c>GatherAssets</c> collects. <c>sky</c>
/// and <c>water</c> record one read each: the body the pin was given, the
/// fields it held afterwards, the notation the frame wrote back, and the
/// exception it threw if it threw one. A read always goes into a fresh frame,
/// which is what <c>DayCycle.replaceSkyFromOSD</c> 164-190 and
/// <c>replaceWaterFromOSD</c> 139-162 do.
/// </para>
///
/// <para>
/// The fixed frames carry a distinct value in every field, so a dropped or
/// swapped field changes the text. <c>sky_degenerate</c> and <c>sky_scaled</c>
/// carry rotations that reach the two branches of OpenMetaverse's
/// <c>Normalize</c> the angle conversion calls, <c>sky_below_horizon</c>
/// carries the one rotation that reaches <c>convertToAngles</c>' third
/// <c>lightnorm</c> branch, 186-187, which no other frame or body did, and
/// <c>sky_lightnorm_boundary</c> the one rotation whose <c>v.Z</c> is exactly
/// <c>-0.12f</c>, so the second branch's comparison width is recorded rather
/// than assumed.
/// </para>
///
/// <para>
/// The reads carry both sides of every cast they exercise. A string in a
/// vector or rotation slot is not refused outright: the implicit <c>OSD</c>
/// operators reach <c>Vector2.Parse</c>, <c>Vector3.Parse</c>,
/// <c>Vector4.Parse</c> and <c>Quaternion.Parse</c>, so a well-formed text is
/// the vector it names and only text those reject throws. Each cast therefore
/// has a malformed read and a well-formed one in both forms, and the
/// well-formed ones are chosen so that a wrong parser cannot match them: a
/// four-component text in a three-wide slot, a spaced one where the space
/// stops the last component, <c>&lt;1,000, 2,000&gt;</c> where every comma
/// splits, and a three-component rotation whose derived <c>W</c> is the
/// identity, a real square root and the <c>1e-6f</c> clamp in turn.
/// </para>
/// </summary>
static class Program
{
    const string Fixture = "frames.json";

    static int Main(string[] args)
    {
        if (args.Length != 4 || args[0] is not ("generate" or "verify") || args[2] != "--revision"
            || args[3].Length != 40 || !args[3].All(Uri.IsHexDigit))
        {
            Console.Error.WriteLine("usage: SkyWaterOracle generate|verify <directory> --revision <40 hex>");
            return 2;
        }

        // The fixture is labelled with the revision it was recorded at and built
        // from the sources the reference root names, so the two are bound here
        // rather than trusted: the argument has to be the pin
        // docs/REFERENCES.md records, and that pin has to be the HEAD of the
        // checkout the assembly was compiled against. The xtask runner passes
        // both from the task's own clone; a manual run with FERROAN_REF naming
        // another checkout fails here instead of writing frames.json under a
        // revision it was not built at.
        string mismatch = ReferenceMismatch(args[3]);
        if (mismatch != null)
        {
            Console.Error.WriteLine("skywater: " + mismatch);
            return 2;
        }

        string path = Path.GetFullPath(Path.Combine(args[1], Fixture));
        Dictionary<string, object> fixture = Build(args[3]);
        string json = JsonSerializer.Serialize(fixture, new JsonSerializerOptions { WriteIndented = true })
            .ReplaceLineEndings("\n") + "\n";

        if (args[0] == "generate")
        {
            Directory.CreateDirectory(Path.GetDirectoryName(path)!);
            File.WriteAllText(path, json);
        }
        else
        {
            if (!File.Exists(path))
            {
                Console.Error.WriteLine($"skywater: missing fixture {path}");
                return 1;
            }
            if (File.ReadAllText(path).ReplaceLineEndings("\n") != json)
            {
                Console.Error.WriteLine("skywater: fixture differs from the pinned observation");
                return 1;
            }
        }

        Console.WriteLine(
            $"skywater: {((List<object>)fixture["sky"]).Count + ((List<object>)fixture["water"]).Count} reads "
            + $"{((Dictionary<string, object>)fixture["frames"]).Count} frames {args[0]} passed");
        return 0;
    }

    // ------------------------------------------------------- revision binding

    /// <summary>
    /// Why the revision the caller named is not the one this observation was
    /// built from, or <see langword="null"/> when it is. The root is the one
    /// baked into this assembly at build time, so a <c>--revision</c> that
    /// disagrees with it, with the pin <c>docs/REFERENCES.md</c> records, or
    /// with that checkout's own <c>HEAD</c> cannot label the fixture. The three
    /// are the same on the <c>cargo xtask skywater</c> path, which passes the
    /// task's clone as <c>-p:FerroanRef</c> and the revision taken from it; the
    /// check is what makes the manual path agree.
    /// </summary>
    static string ReferenceMismatch(string revision)
    {
        string root = typeof(Program).Assembly
            .GetCustomAttributes<AssemblyMetadataAttribute>()
            .FirstOrDefault(attribute => attribute.Key == "FerroanRef")?.Value;
        if (string.IsNullOrEmpty(root))
        {
            return "the assembly carries no FerroanRef metadata; build it from the project, not a copied output";
        }
        if (!Path.IsPathFullyQualified(root))
        {
            return $"the reference root {root} is not an absolute path";
        }
        string pin;
        try
        {
            pin = ReferencePins.Revision("OpenSim-Tranquillity");
        }
        catch (Exception error)
        {
            return error.Message;
        }
        if (revision != pin)
        {
            return $"--revision {revision} is not the pin docs/REFERENCES.md records for OpenSim-Tranquillity, {pin}";
        }
        string checkout = Path.Combine(root, "OpenSim-Tranquillity");
        if (!Directory.Exists(checkout))
        {
            return $"the reference root names no OpenSim-Tranquillity checkout at {checkout}";
        }
        string head = Git(checkout, "rev-parse", "HEAD");
        if (head == null)
        {
            return $"could not read the revision of {checkout}";
        }
        return head == pin
            ? null
            : $"{checkout} is at {head}, so the sources compiled are not the pin {pin} this fixture would be labelled with";
    }

    /// <summary>
    /// <c>git</c>'s trimmed standard output, or <see langword="null"/> when the
    /// command could not run or failed. The reference checkout is read, never
    /// modified.
    /// </summary>
    static string Git(string directory, params string[] gitArgs)
    {
        var start = new ProcessStartInfo("git")
        {
            WorkingDirectory = directory,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            UseShellExecute = false,
        };
        start.ArgumentList.Add("-C");
        start.ArgumentList.Add(directory);
        foreach (string argument in gitArgs)
        {
            start.ArgumentList.Add(argument);
        }
        try
        {
            using Process process = Process.Start(start);
            string output = process.StandardOutput.ReadToEnd();
            process.WaitForExit();
            return process.ExitCode == 0 ? output.Trim() : null;
        }
        catch (Exception)
        {
            return null;
        }
    }

    // ---------------------------------------------------------------- frames

    static Dictionary<string, object> Build(string revision)
    {
        var skyDefault = new SkyData();
        var skyFixed = FixedSky();
        var skyDegenerate = new SkyData
        {
            sun_rotation = new Quaternion(0, 0, 0, 0),
            moon_rotation = new Quaternion(0, 0, 0, 0),
        };
        var skyScaled = new SkyData
        {
            sun_rotation = new Quaternion(2, 0, 0, 0),
            moon_rotation = new Quaternion(0, 0, 0, 0.5f),
        };
        // ViewerEnvironment.convertToAngles' third lightnorm branch, 186-187:
        // v.Z <= -0.12 answers (-v.Y, -v.Z, -v.X, 1). Xrot normalises the
        // quaternion first, so (1, 2, 3, 4) becomes (1, 2, 3, 4)/sqrt(30) and v
        // is (4/30, 28/30, -10/30), that is (2/15, 14/15, -1/3), whose own
        // length is 1 — so v.Z is -1/3, well past the -0.12 the branch tests,
        // and the sun sits 19.5 degrees below the horizon. The other four sky
        // frames put the sun at or above it, which is the first branch, or
        // within 0.12 of it — sky_fixed's v.Z is -0.006734, the second — so
        // nothing recorded reached this branch then and a sign or component
        // error in it would have left every frame and every read green.
        var skyBelowHorizon = new SkyData
        {
            sun_rotation = new Quaternion(1, 2, 3, 4),
        };
        // ViewerEnvironment.convertToAngles' second lightnorm arm, 180-184, at
        // the one value that tells its comparison width apart: `v.Z` exactly
        // `-0.12f`. The arm is `else if (v.Z > -0.12)` where `v.Z` is a float
        // and `-0.12` a C# `double` literal, so the pin widens the float to
        // `-0.119999997317790985107421875`, which is above the `double` `-0.12`,
        // and takes this arm; an `f32` comparison takes the third at 186-187
        // and negates all three components. Measured against the assembly:
        // `float z = -0.12f; z > -0.12` is `true`, `z > (float)(-0.12)` is
        // `false`. `Xrot` normalises the rotation first and `normalize3` then
        // divides by a length of exactly one, so the frame needed a rotation
        // whose `v.Z` lands on that float. Of the four million floats scanned
        // either side of `0.060435` in `q = (0, y, 0, 1)`, exactly one does:
        // `0x3D76A6B4`, written below. No other frame reaches the arm this
        // narrowly — the default, `degenerate` and `scaled` put the sun at or
        // above the horizon, `fixed` is `-0.006734` and `below_horizon` is
        // `-1/3`.
        var skyLightnormBoundary = new SkyData
        {
            sun_rotation = new Quaternion(0, 0.060217574f, 0, 1),
        };
        var waterDefault = new WaterData();
        var waterFixed = FixedWater();

        var frames = new Dictionary<string, object>
        {
            ["sky_default"] = SkyFrame(skyDefault),
            ["sky_fixed"] = SkyFrame(skyFixed),
            ["sky_degenerate"] = SkyFrame(skyDegenerate),
            ["sky_scaled"] = SkyFrame(skyScaled),
            ["sky_below_horizon"] = SkyFrame(skyBelowHorizon),
            ["sky_lightnorm_boundary"] = SkyFrame(skyLightnormBoundary),
            ["water_default"] = WaterFrame(waterDefault),
            ["water_fixed"] = WaterFrame(waterFixed),
        };

        var sky = new List<object>();
        sky.AddRange(SkyAssetCases(skyDefault, skyFixed, skyDegenerate, skyScaled));
        sky.AddRange(SkyWindlightCases(skyDefault, skyFixed, skyDegenerate, skyScaled));
        var water = new List<object>();
        water.AddRange(WaterAssetCases(waterDefault, waterFixed));
        water.AddRange(WaterWindlightCases(waterDefault, waterFixed));

        return new Dictionary<string, object>
        {
            ["pin"] = revision,
            ["sources"] = new[]
            {
                "Source/OpenSim.Framework/ViewerSky.cs",
                "Source/OpenSim.Framework/ViewerWater.cs",
                "Source/OpenSim.Framework/ViewerEnvironment.cs",
                "Source/OpenSim.Framework/Util.cs",
            },
            ["asset_type_texture"] = (sbyte)AssetType.Texture,
            ["frames"] = frames,
            ["sky"] = sky,
            ["water"] = water,
        };
    }

    static SkyData FixedSky()
    {
        var sky = new SkyData
        {
            abscoefA = new SkyData.AbsCoefData(11f, 12f, 13f, 14f, 15f),
            abscoefB = new SkyData.AbsCoefData(21f, 22f, 23f, 24f, 25f),
            rayleigh_config = new SkyData.AbsCoefData(31f, 32f, 33f, 34f, 35f),
            mieconf = new SkyData.mCoefData(41f, 42f, 43f, 44f, 45f, 46f),
            ambient = new Vector3(101f, 102f, 103f),
            blue_density = new Vector3(104f, 105f, 106f),
            blue_horizon = new Vector3(107f, 108f, 109f),
            cloud_color = new Vector3(110f, 111f, 112f),
            cloud_pos_density1 = new Vector3(113f, 114f, 115f),
            cloud_pos_density2 = new Vector3(116f, 117f, 118f),
            cloud_scale = 119f,
            cloud_scroll_rate = new Vector2(120f, 121f),
            cloud_shadow = 122f,
            density_multiplier = 123f,
            distance_multiplier = 124f,
            gamma = 125f,
            glow = new Vector3(126f, 127f, 128f),
            haze_density = 129f,
            haze_horizon = 130f,
            max_y = 131f,
            star_brightness = 132f,
            sunlight_color = new Vector4(133f, 134f, 135f, 136f),
            Name = "FixedSky",
            cloud_variance = 137f,
            dome_offset = 138f,
            dome_radius = 139f,
            droplet_radius = 140f,
            ice_level = 141f,
            HasRefProbe = true,
            reflectionProbeAmbiance = 142f,
            moisture_level = 143f,
            sky_bottom_radius = 144f,
            sky_top_radius = 145f,
            sun_arc_radians = 146f,
            sun_rotation = new Quaternion(147f, 148f, 149f, 150f),
            sun_scale = 151f,
            moon_brightness = 152f,
            moon_rotation = new Quaternion(153f, 154f, 155f, 156f),
            moon_scale = 157f,
            planet_radius = 158f,
        };
        // ViewerSky.cs 126-131 declares the six texture ids without an access
        // modifier, so they are private. The fixed frame sets them through
        // reflection and leaves rainbow_id zero, which GatherAssets skips.
        SetId(sky, "bloom_id", "00000000-0000-4000-8000-0000000000f1");
        SetId(sky, "cloud_id", "00000000-0000-4000-8000-0000000000f2");
        SetId(sky, "halo_id", "00000000-0000-4000-8000-0000000000f3");
        SetId(sky, "moon_id", "00000000-0000-4000-8000-0000000000f4");
        SetId(sky, "rainbow_id", UUID.Zero.ToString());
        SetId(sky, "sun_id", "00000000-0000-4000-8000-0000000000f5");
        return sky;
    }

    static WaterData FixedWater() => new()
    {
        normalMap = new UUID("00000000-0000-4000-8000-0000000000a1"),
        transpTexture = UUID.Zero,
        blurMultiplier = 201f,
        fresnelOffset = 202f,
        fresnelScale = 203f,
        normScale = new Vector3(204f, 205f, 206f),
        scaleAbove = 207f,
        scaleBelow = 208f,
        underWaterFogMod = 209f,
        waterFogColor = new Vector3(210f, 211f, 212f),
        waterFogDensity = 213f,
        wave1Dir = new Vector2(214f, 215f),
        wave2Dir = new Vector2(216f, 217f),
        Name = "FixedWater",
    };

    static Dictionary<string, object> SkyFrame(SkyData sky)
    {
        Dictionary<UUID, sbyte> gathered = [];
        sky.GatherAssets(gathered);
        return new Dictionary<string, object>
        {
            ["fields"] = SkyFields(sky),
            ["to_osd"] = Notation(sky.ToOSD()),
            ["to_wlosd"] = Notation(sky.ToWLOSD()),
            ["gathered"] = Gathered(gathered),
        };
    }

    static Dictionary<string, object> WaterFrame(WaterData water)
    {
        Dictionary<UUID, sbyte> gathered = [];
        water.GatherAssets(gathered);
        return new Dictionary<string, object>
        {
            ["fields"] = WaterFields(water),
            ["to_osd"] = Notation(water.ToOSD()),
            ["to_wlosd"] = Notation(water.ToWLOSD()),
            ["gathered"] = Gathered(gathered),
        };
    }

    static Dictionary<string, object> SkyFields(SkyData sky) => new()
    {
        ["abscoef_a"] = Coef(sky.abscoefA),
        ["abscoef_b"] = Coef(sky.abscoefB),
        ["rayleigh_config"] = Coef(sky.rayleigh_config),
        ["mie_config"] = Mie(sky.mieconf),
        ["bloom_id"] = Id(sky, "bloom_id"),
        ["cloud_id"] = Id(sky, "cloud_id"),
        ["halo_id"] = Id(sky, "halo_id"),
        ["moon_id"] = Id(sky, "moon_id"),
        ["rainbow_id"] = Id(sky, "rainbow_id"),
        ["sun_id"] = Id(sky, "sun_id"),
        ["ambient"] = Vec(sky.ambient),
        ["blue_density"] = Vec(sky.blue_density),
        ["blue_horizon"] = Vec(sky.blue_horizon),
        ["cloud_color"] = Vec(sky.cloud_color),
        ["cloud_pos_density1"] = Vec(sky.cloud_pos_density1),
        ["cloud_pos_density2"] = Vec(sky.cloud_pos_density2),
        ["cloud_scale"] = sky.cloud_scale,
        ["cloud_scroll_rate"] = Vec(sky.cloud_scroll_rate),
        ["cloud_shadow"] = sky.cloud_shadow,
        ["density_multiplier"] = sky.density_multiplier,
        ["distance_multiplier"] = sky.distance_multiplier,
        ["gamma"] = sky.gamma,
        ["glow"] = Vec(sky.glow),
        ["haze_density"] = sky.haze_density,
        ["haze_horizon"] = sky.haze_horizon,
        ["max_y"] = sky.max_y,
        ["star_brightness"] = sky.star_brightness,
        ["sunlight_color"] = Vec(sky.sunlight_color),
        ["name"] = sky.Name,
        ["cloud_variance"] = sky.cloud_variance,
        ["dome_offset"] = sky.dome_offset,
        ["dome_radius"] = sky.dome_radius,
        ["droplet_radius"] = sky.droplet_radius,
        ["ice_level"] = sky.ice_level,
        ["has_ref_probe"] = sky.HasRefProbe,
        ["reflection_probe_ambiance"] = sky.reflectionProbeAmbiance,
        ["moisture_level"] = sky.moisture_level,
        ["sky_bottom_radius"] = sky.sky_bottom_radius,
        ["sky_top_radius"] = sky.sky_top_radius,
        ["sun_arc_radians"] = sky.sun_arc_radians,
        ["sun_rotation"] = Vec(sky.sun_rotation),
        ["sun_scale"] = sky.sun_scale,
        ["moon_brightness"] = sky.moon_brightness,
        ["moon_rotation"] = Vec(sky.moon_rotation),
        ["moon_scale"] = sky.moon_scale,
        ["planet_radius"] = sky.planet_radius,
    };

    static Dictionary<string, object> WaterFields(WaterData water) => new()
    {
        ["normal_map"] = water.normalMap.ToString(),
        ["transp_texture"] = water.transpTexture.ToString(),
        ["blur_multiplier"] = water.blurMultiplier,
        ["fresnel_offset"] = water.fresnelOffset,
        ["fresnel_scale"] = water.fresnelScale,
        ["norm_scale"] = Vec(water.normScale),
        ["scale_above"] = water.scaleAbove,
        ["scale_below"] = water.scaleBelow,
        ["under_water_fog_mod"] = water.underWaterFogMod,
        ["water_fog_color"] = Vec(water.waterFogColor),
        ["water_fog_density"] = water.waterFogDensity,
        ["wave1_dir"] = Vec(water.wave1Dir),
        ["wave2_dir"] = Vec(water.wave2Dir),
        ["name"] = water.Name,
    };

    static Dictionary<string, object> Coef(SkyData.AbsCoefData coef) => new()
    {
        ["constant_term"] = coef.constant_term,
        ["exp_scale"] = coef.exp_scale,
        ["exp_term"] = coef.exp_term,
        ["linear_term"] = coef.linear_term,
        ["width"] = coef.width,
    };

    static Dictionary<string, object> Mie(SkyData.mCoefData coef) => new()
    {
        ["anisotropy"] = coef.anisotropy,
        ["constant_term"] = coef.constant_term,
        ["exp_scale"] = coef.exp_scale,
        ["exp_term"] = coef.exp_term,
        ["linear_term"] = coef.linear_term,
        ["width"] = coef.width,
    };

    static List<object> Gathered(Dictionary<UUID, sbyte> gathered) => gathered
        .OrderBy(pair => pair.Key.ToString(), StringComparer.Ordinal)
        .Select(pair => (object)new object[] { pair.Key.ToString(), (int)pair.Value })
        .ToList();

    static float[] Vec(Vector3 value) => [value.X, value.Y, value.Z];
    static float[] Vec(Vector4 value) => [value.X, value.Y, value.Z, value.W];
    static float[] Vec(Vector2 value) => [value.X, value.Y];
    static float[] Vec(Quaternion value) => [value.X, value.Y, value.Z, value.W];

    static string Id(SkyData sky, string field)
    {
        FieldInfo info = typeof(SkyData)
            .GetField(field, BindingFlags.Instance | BindingFlags.NonPublic)!;
        return info.GetValue(sky) is UUID id ? id.ToString() : throw new InvalidOperationException(field);
    }

    static void SetId(SkyData sky, string field, string value) => typeof(SkyData)
        .GetField(field, BindingFlags.Instance | BindingFlags.NonPublic)!
        .SetValue(sky, new UUID(value));

    static string Notation(OSD osd) => OSDParser.SerializeLLSDNotation(osd);

    // ------------------------------------------------------------- read cases

    /// <summary>
    /// One <c>FromOSD</c> or <c>FromWLOSD</c> call into a fresh frame, recorded
    /// with the fields it left, the notation the frame wrote back and the
    /// exception it threw. The pin's own throw is the observation, so the call
    /// is not wrapped in anything of the oracle's.
    /// </summary>
    static object Read(
        string name,
        string start,
        string frameName,
        OSD body,
        bool water,
        bool windlight,
        string[] pick)
    {
        var result = new Dictionary<string, object>
        {
            ["name"] = name,
            ["start"] = start,
            ["frame_name"] = frameName,
            ["form"] = windlight ? "windlight" : "asset",
            ["input"] = Notation(body),
            ["fields"] = null,
            ["again"] = null,
            ["error"] = null,
        };
        try
        {
            Dictionary<string, object> fields;
            string again;
            if (water)
            {
                var frame = new WaterData();
                if (windlight)
                {
                    frame.FromWLOSD(frameName, body);
                    again = Notation(frame.ToWLOSD());
                }
                else
                {
                    frame.FromOSD(frameName, Body(body));
                    again = Notation(frame.ToOSD());
                }
                fields = WaterFields(frame);
            }
            else
            {
                var frame = new SkyData();
                if (windlight)
                {
                    frame.FromWLOSD(frameName, body);
                    again = Notation(frame.ToWLOSD());
                }
                else
                {
                    frame.FromOSD(frameName, Body(body));
                    again = Notation(frame.ToOSD());
                }
                fields = SkyFields(frame);
            }
            result["fields"] = Pick(fields, pick);
            result["again"] = again;
        }
        catch (Exception error)
        {
            result["error"] = Describe(error);
        }
        return result;
    }

    static string Describe(Exception error) => $"{error.GetType().Name}: {error.Message}";

    static Dictionary<string, object> Pick(Dictionary<string, object> all, string[] keys) =>
        keys.Select(key => new KeyValuePair<string, object>(key, all[key]))
            .ToDictionary(pair => pair.Key, pair => pair.Value);

    static OSDMap Body(OSD osd) => (OSDMap)osd;

    static OSDMap WithKey(OSDMap map, string key, OSD value)
    {
        OSDMap copy = [];
        foreach (KeyValuePair<string, OSD> pair in map)
            copy[pair.Key] = pair.Value;
        copy[key] = value;
        return copy;
    }

    /// <summary>The 46 recorded sky fields, in the port's order.</summary>
    static readonly string[] SkyAll =
    [
        "abscoef_a", "abscoef_b", "rayleigh_config", "mie_config", "bloom_id", "cloud_id",
        "halo_id", "moon_id", "rainbow_id", "sun_id", "ambient", "blue_density", "blue_horizon",
        "cloud_color", "cloud_pos_density1", "cloud_pos_density2", "cloud_scale",
        "cloud_scroll_rate", "cloud_shadow", "density_multiplier", "distance_multiplier",
        "gamma", "glow", "haze_density", "haze_horizon", "max_y", "star_brightness",
        "sunlight_color", "name", "cloud_variance", "dome_offset", "dome_radius",
        "droplet_radius", "ice_level", "has_ref_probe", "reflection_probe_ambiance",
        "moisture_level", "sky_bottom_radius", "sky_top_radius", "sun_arc_radians",
        "sun_rotation", "sun_scale", "moon_brightness", "moon_rotation", "moon_scale",
        "planet_radius",
    ];

    /// <summary>The 14 recorded water fields, in the port's order.</summary>
    static readonly string[] WaterAll =
    [
        "normal_map", "transp_texture", "blur_multiplier", "fresnel_offset", "fresnel_scale",
        "norm_scale", "scale_above", "scale_below", "under_water_fog_mod", "water_fog_color",
        "water_fog_density", "wave1_dir", "wave2_dir", "name",
    ];

    /// <summary>The seven fields `ViewerSky.cs` 377-393 reads from the haze sub-map.</summary>
    static readonly string[] Haze =
    [
        "ambient", "blue_density", "blue_horizon", "density_multiplier",
        "distance_multiplier", "haze_density", "haze_horizon",
    ];

    static readonly string[] Coefs = ["abscoef_a", "abscoef_b"];

    /// <summary>The six ids `ViewerSky.cs` 339, 343, 367, 409, 417 and 435 read.</summary>
    static readonly string[] Ids =
    [
        "bloom_id", "cloud_id", "halo_id", "moon_id", "rainbow_id", "sun_id",
    ];

    static List<object> SkyAssetCases(
        SkyData skyDefault,
        SkyData skyFixed,
        SkyData skyDegenerate,
        SkyData skyScaled)
    {
        List<object> cases =
        [
            Read("default-round-trip", "sky_default", "RenamedSky", skyDefault.ToOSD(), false, false, SkyAll),
            Read("fixed-round-trip", "sky_fixed", "FixedSky", skyFixed.ToOSD(), false, false, SkyAll),
            Read("degenerate-round-trip", "sky_degenerate", "DegenerateSky", skyDegenerate.ToOSD(),
                false, false, SkyAll),
            Read("scaled-round-trip", "sky_scaled", "ScaledSky", skyScaled.ToOSD(), false, false, SkyAll),
        ];

        // ViewerSky.cs 329-337: the second absorption element is read into
        // abscoefA again at 335, so abscoefB keeps what it held.
        OSDArray two =
        [
            new OSDMap { ["constant_term"] = 1001f, ["exp_scale"] = 1002f, ["exp_term"] = 1003f,
                ["linear_term"] = 1004f, ["width"] = 1005f },
            new OSDMap { ["constant_term"] = 2001f, ["exp_scale"] = 2002f, ["exp_term"] = 2003f,
                ["linear_term"] = 2004f, ["width"] = 2005f },
        ];
        cases.Add(Read("absorption-two-distinct", "sky_default", "Absorbed",
            new OSDMap { ["absorption_config"] = two }, false, false, Coefs));
        cases.Add(Read("absorption-one", "sky_default", "Absorbed",
            new OSDMap { ["absorption_config"] = new OSDArray { two[0] } }, false, false, Coefs));
        cases.Add(Read("absorption-empty", "sky_default", "Absorbed",
            new OSDMap { ["absorption_config"] = new OSDArray() }, false, false, Coefs));
        cases.Add(Read("absorption-not-array", "sky_default", "Absorbed",
            new OSDMap { ["absorption_config"] = new OSDMap { ["width"] = 1005f } }, false, false, Coefs));
        cases.Add(Read("absorption-element-not-a-map", "sky_default", "Absorbed",
            new OSDMap { ["absorption_config"] = new OSDArray { 5 } }, false, false, Coefs));
        cases.Add(Read("mie-empty", "sky_default", "Mie",
            new OSDMap { ["mie_config"] = new OSDArray() }, false, false, ["mie_config"]));
        cases.Add(Read("rayleigh-element-not-a-map", "sky_default", "Rayleigh",
            new OSDMap { ["rayleigh_config"] = new OSDArray { "width" } }, false, false,
            ["rayleigh_config"]));

        // 371-375 sets HasRefProbe and never clears it.
        cases.Add(Read("reflection-probe", "sky_default", "Probe",
            new OSDMap { ["reflection_probe_ambiance"] = 301f }, false, false,
            ["has_ref_probe", "reflection_probe_ambiance"]));

        // 441-450 takes a four-wide sunlight_color as it stands and any other
        // array as a three-wide one with a zero W.
        cases.Add(Read("sunlight-three", "sky_default", "Sun",
            new OSDMap { ["sunlight_color"] = new OSDArray { 301f, 302f, 303f } }, false, false,
            ["sunlight_color"]));
        cases.Add(Read("sunlight-five", "sky_default", "Sun",
            new OSDMap { ["sunlight_color"] = new OSDArray { 301f, 302f, 303f, 304f, 305f } },
                false, false, ["sunlight_color"]));
        cases.Add(Read("sunlight-map", "sky_default", "Sun",
            new OSDMap { ["sunlight_color"] = new OSDMap { ["x"] = 301f } }, false, false,
            ["sunlight_color"]));
        cases.Add(Read("sunlight-string", "sky_default", "Sun",
            new OSDMap { ["sunlight_color"] = "not a colour" }, false, false, ["sunlight_color"]));

        // 411 and 437 cast to Quaternion and 351 to Vector2. Neither branch had
        // a recorded case, so a wrong answer in either would have stayed green:
        // a string and a wrong-length array in each.
        cases.Add(Read("sun-rotation-string", "sky_default", "Rot",
            new OSDMap { ["sun_rotation"] = "not a rotation" }, false, false, ["sun_rotation"]));
        cases.Add(Read("moon-rotation-string", "sky_default", "Rot",
            new OSDMap { ["moon_rotation"] = "not a rotation" }, false, false, ["moon_rotation"]));
        cases.Add(Read("sun-rotation-three", "sky_default", "Rot",
            new OSDMap { ["sun_rotation"] = new OSDArray { 301f, 302f, 303f } }, false, false,
            ["sun_rotation"]));
        cases.Add(Read("cloud-scroll-rate-string", "sky_default", "Scroll",
            new OSDMap { ["cloud_scroll_rate"] = "not a rate" }, false, false,
            ["cloud_scroll_rate"]));
        cases.Add(Read("cloud-scroll-rate-three", "sky_default", "Scroll",
            new OSDMap { ["cloud_scroll_rate"] = new OSDArray { 301f, 302f, 303f } }, false, false,
            ["cloud_scroll_rate"]));
        // The right length with a component that is not a number. The two cases
        // above stop at the arm and the round trips carry numbers only, so
        // nothing recorded whether the element inside a four-wide or two-wide
        // array goes through the float cast, which never throws, or through
        // something that refuses it. A boolean is 1 here for the same reason
        // cloud-scale-boolean answers 1, and a string is 0.
        cases.Add(Read("sun-rotation-non-numbers", "sky_default", "Rot",
            new OSDMap { ["sun_rotation"] = new OSDArray { "not a number", 302f, 303f, 304f } },
                false, false, ["sun_rotation"]));
        cases.Add(Read("moon-rotation-non-numbers", "sky_default", "Rot",
            new OSDMap
            {
                ["moon_rotation"] = new OSDArray { 1.5f, "not a number", true, 304f },
            }, false, false, ["moon_rotation"]));
        cases.Add(Read("cloud-scroll-rate-non-numbers", "sky_default", "Scroll",
            new OSDMap { ["cloud_scroll_rate"] = new OSDArray { "not a number", 302f } },
                false, false, ["cloud_scroll_rate"]));

        // 349, 363 and 430 assign a float field straight from the OSD, and 341
        // does the same for a vector whose components then go through that cast.
        // None of the forms below is a number, and the float cast never throws.
        cases.Add(Read("star-brightness-numeric-string", "sky_default", "Star",
            new OSDMap { ["star_brightness"] = "301.5" }, false, false, ["star_brightness"]));
        cases.Add(Read("cloud-scale-boolean", "sky_default", "Star",
            new OSDMap { ["cloud_scale"] = true }, false, false, ["cloud_scale"]));
        cases.Add(Read("gamma-array", "sky_default", "Star",
            new OSDMap { ["gamma"] = new OSDArray { 301f } }, false, false, ["gamma"]));
        cases.Add(Read("cloud-color-element-string", "sky_default", "Star",
            new OSDMap { ["cloud_color"] = new OSDArray { "not a number", 301f, 302f } },
                false, false, ["cloud_color"]));

        // 377 matches with `is OSDMap` rather than casting the value, so a
        // legacy_haze that is not a map is skipped and the seven fields inside
        // it keep whatever the frame held; 379-392 then read each key present.
        // No recorded body put a non-map or an empty map here.
        cases.Add(Read("legacy-haze-string", "sky_default", "Haze",
            new OSDMap { ["legacy_haze"] = "not haze" }, false, false, Haze));
        cases.Add(Read("legacy-haze-empty-map", "sky_default", "Haze",
            new OSDMap { ["legacy_haze"] = new OSDMap() }, false, false, Haze));
        cases.Add(Read("legacy-haze-ambient-string", "sky_default", "Haze",
            new OSDMap { ["legacy_haze"] = new OSDMap { ["ambient"] = "not a vector" } },
                false, false, Haze));

        // The string cases above all carry text no `Parse` can read, so they
        // cannot tell a cast that parses a well-formed string from one that
        // refuses every string. The implicit `OSD` casts reach
        // `Vector2.Parse`, `Vector3.Parse`, `Vector4.Parse` and
        // `Quaternion.Parse` for `OSDType.String` (StructuredData.cs 607-612
        // and 1080-1086), so `<0.5, 0.5, 0.5>` in `cloud_color` is that
        // vector and only text those reject throws. Measured against the
        // 1.2.9 assemblies the pin ships, cast and `Parse` agreeing on every
        // one of 328 text-and-cast pairs; `docs/found/Q569a.md` carries the
        // table and the 18953-row differential. Each case below discriminates
        // one rule of the parser rather than repeating one.
        cases.Add(Read("cloud-color-vector-string", "sky_default", "Vec",
            new OSDMap { ["cloud_color"] = "<0.5, 0.5, 0.5>" }, false, false, ["cloud_color"]));
        // The first opening bracket may be preceded by arbitrary text, and
        // without one the parse starts at the beginning of the string.
        cases.Add(Read("cloud-pos-density1-bare", "sky_default", "Vec",
            new OSDMap { ["cloud_pos_density1"] = "0.25, 0.5, 0.75" }, false, false,
            ["cloud_pos_density1"]));
        // A three-wide cast refuses four components, and the space around a
        // component is what stops the last one, so a spaced four-wide text is
        // refused where a spaced three-wide text is not.
        cases.Add(Read("cloud-pos-density2-four", "sky_default", "Vec",
            new OSDMap { ["cloud_pos_density2"] = "<1, 2, 3, 4>" }, false, false,
            ["cloud_pos_density2"]));
        cases.Add(Read("glow-spaced", "sky_default", "Vec",
            new OSDMap { ["glow"] = "< 1 , 2 , 3 >" }, false, false, ["glow"]));
        // A rotation string with three components and a closing bracket gets a
        // derived `W`: `1 - X*X - Y*Y - Z*Z` subtracted in that order, and
        // `sqrt` of it only above `1e-6f`. `<2, 0, 0>` is below the clamp,
        // `<0, 0, 0>` the identity and `<0.5, 0.5, 0.5>` a `W` that is not the
        // default. None of the three reaches the clamp's edge or tells the
        // order apart from a sum, so the six below do, each at the ulp or a binade clear of it: the
        // two whose `t` is `1e-6f` exactly answer `0`, which is what tells `>`
        // from `>=`; the one float below answers `0`; the one float above
        // answers `sqrt(t)`; `<0.99999905, 0, 0>` is a binade clear of it and
        // answers `sqrt(t)`; and `(0.9, 0.1, 0.1)` answers the sequential
        // `0.41231063` rather than the summed `0.41231066`. Every one of those
        // numbers is what the pin answers here, so `cargo xtask skywater
        // generate` reproduces the table `vector_text.rs`'s clamp test asserts
        // rather than leaving it hand-copied from a probe.
        cases.Add(Read("sun-rotation-derived-w-identity", "sky_default", "Rot",
            new OSDMap { ["sun_rotation"] = "<0, 0, 0>" }, false, false, ["sun_rotation"]));
        cases.Add(Read("moon-rotation-derived-w", "sky_default", "Rot",
            new OSDMap { ["moon_rotation"] = "<0.5, 0.5, 0.5>" }, false, false,
            ["moon_rotation"]));
        cases.Add(Read("sun-rotation-derived-w-clamped", "sky_default", "Rot",
            new OSDMap { ["sun_rotation"] = "<2, 0, 0>" }, false, false, ["sun_rotation"]));
        cases.Add(Read("sun-rotation-derived-w-at-clamp", "sky_default", "Rot",
            new OSDMap { ["sun_rotation"] = "<0.99999857, 0.0013641932, 0>" }, false, false,
            ["sun_rotation"]));
        cases.Add(Read("moon-rotation-derived-w-at-clamp", "sky_default", "Rot",
            new OSDMap { ["moon_rotation"] = "<0.9999991, 0.0008877721, 0>" }, false, false,
            ["moon_rotation"]));
        cases.Add(Read("sun-rotation-derived-w-under-clamp", "sky_default", "Rot",
            new OSDMap { ["sun_rotation"] = "<0.99999905, 0.0009525485, 0>" }, false, false,
            ["sun_rotation"]));
        cases.Add(Read("sun-rotation-derived-w-over-clamp", "sky_default", "Rot",
            new OSDMap { ["sun_rotation"] = "<0.99999774, 0.0018788169, 0>" }, false, false,
            ["sun_rotation"]));
        cases.Add(Read("moon-rotation-derived-w-far-above-clamp", "sky_default", "Rot",
            new OSDMap { ["moon_rotation"] = "<0.99999905, 0, 0>" }, false, false,
            ["moon_rotation"]));
        cases.Add(Read("moon-rotation-derived-w-subtraction-order", "sky_default", "Rot",
            new OSDMap { ["moon_rotation"] = "<0.9, 0.1, 0.1>" }, false, false,
            ["moon_rotation"]));
        // The four-component side of the same rule, which the nine above never
        // reached: every rotation string the recording carried either threw or
        // gave three components and a `>`, and the two four-component rotations
        // anywhere in the repository — Q222's `0,0,0,1` and `1,0,0,0` — are
        // exactly the values `derived_w` answers, so a parser that overwrote a
        // supplied `W` with the derived one stayed green on all of them.
        // `<0.5, 0.5, 0.5, 0.25>` is the text whose `W` is not `sqrt(0.25)`:
        // the pin answers `0.25` and the derived rule would answer `0.5`.
        // Measured against the 1.2.9 assemblies over 4,000 random
        // four-component rotations, every one of which kept its own `W`.
        cases.Add(Read("sun-rotation-four-supplied-w", "sky_default", "Rot",
            new OSDMap { ["sun_rotation"] = "<0.5, 0.5, 0.5, 0.25>" }, false, false,
            ["sun_rotation"]));
        cases.Add(Read("moon-rotation-four-supplied-w", "sky_default", "Rot",
            new OSDMap { ["moon_rotation"] = "<0.5, 0.5, 0.5, 0.25>" }, false, false,
            ["moon_rotation"]));
        // The pair cast, which does not stop its last component at a space and
        // splits `1,000` into `1` and `000` rather than reading one thousand.
        cases.Add(Read("cloud-scroll-rate-vector-string", "sky_default", "Scroll",
            new OSDMap { ["cloud_scroll_rate"] = "<3, -4>" }, false, false,
            ["cloud_scroll_rate"]));
        cases.Add(Read("cloud-scroll-rate-bare-thousands", "sky_default", "Scroll",
            new OSDMap { ["cloud_scroll_rate"] = "1,000" }, false, false,
            ["cloud_scroll_rate"]));
        cases.Add(Read("cloud-scroll-rate-three-string", "sky_default", "Scroll",
            new OSDMap { ["cloud_scroll_rate"] = "<1, 2, 3>" }, false, false,
            ["cloud_scroll_rate"]));
        // 377-392 reads the seven haze keys from the sub-map through the same
        // casts, and only its malformed side was recorded.
        cases.Add(Read("legacy-haze-ambient-vector-string", "sky_default", "Haze",
            new OSDMap
            {
                ["legacy_haze"] = new OSDMap { ["ambient"] = "<0.25, 0.5, 0.75>" },
            }, false, false, Haze));

        cases.Add(Read("empty-map", "sky_default", "Empty", new OSDMap(), false, false, SkyAll));

        // The UUID cast: a braced upper-case text, a padded one, and one a
        // UUID cannot parse.
        cases.Add(Read("uuid-forms", "sky_default", "Ids",
            new OSDMap
            {
                ["bloom_id"] = "{3C59F7FE-9DC8-47F9-8AAF-A9DD1FBC3BEF}",
                ["cloud_id"] = "  1dc1368f-e8fe-f02d-a08d-9d9f11c1af6b  ",
                ["halo_id"] = "12149143-f599-91a7-77ac-b52a3c0f59c",
            }, false, false, ["bloom_id", "cloud_id", "halo_id"]));

        // The same operator on the forms `uuid-forms` does not reach. 339, 343,
        // 367, 409, 417 and 435 each write `bloom_id = otmp;` with otmp an OSD,
        // so the answer is OpenMetaverse's OSD-to-UUID operator, and measured
        // against 1.2.9 it answers UUID.Zero for every form that is neither a
        // string nor a UUID — including a binary carrying a UUID's own sixteen
        // bytes in big-endian order. `Llsd::as_uuid` parses those bytes, so the
        // port has to refuse the binary form rather than defer to it.
        cases.Add(Read("id-forms-binary", "sky_default", "Ids",
            new OSDMap
            {
                ["bloom_id"] = new byte[]
                {
                    0x1d, 0xc1, 0x36, 0x8f, 0xe8, 0xfe, 0xf0, 0x2d,
                    0xa0, 0x8d, 0x9d, 0x9f, 0x11, 0xc1, 0xaf, 0x6b,
                },
                ["cloud_id"] = new byte[] { 1, 2, 3, 4 },
                ["halo_id"] = 7,
                ["moon_id"] = 1.5,
                ["rainbow_id"] = true,
                ["sun_id"] = false,
            }, false, false, Ids));
        cases.Add(Read("id-forms-other", "sky_default", "Ids",
            new OSDMap
            {
                ["bloom_id"] = new Uri("urn:uuid:1dc1368f-e8fe-f02d-a08d-9d9f11c1af6b"),
                ["cloud_id"] = new DateTime(2020, 1, 2, 3, 4, 5, DateTimeKind.Utc),
                ["halo_id"] = new OSDArray { "1dc1368f-e8fe-f02d-a08d-9d9f11c1af6b" },
                ["moon_id"] = new OSDMap { ["a"] = 1 },
                ["rainbow_id"] = UUID.Parse("1dc1368f-e8fe-f02d-a08d-9d9f11c1af6b"),
                ["sun_id"] = "1dc1368fe8fef02da08d9d9f11c1af6b",
            }, false, false, Ids));

        // 451 takes the argument, not a "name" the map happens to carry.
        cases.Add(Read("name-key-ignored", "sky_default", "ArgumentName",
            WithKey(Body(skyDefault.ToOSD()), "name", "FromTheMap"), false, false, ["name"]));

        return cases;
    }

    static List<object> SkyWindlightCases(
        SkyData skyDefault,
        SkyData skyFixed,
        SkyData skyDegenerate,
        SkyData skyScaled) =>
    [
        Read("default-round-trip", "sky_default", "DefaultSky", skyDefault.ToWLOSD(), false, true, SkyAll),
        Read("fixed-round-trip", "sky_fixed", "FixedSky", skyFixed.ToWLOSD(), false, true, SkyAll),
        Read("degenerate-round-trip", "sky_degenerate", "DegenerateSky", skyDegenerate.ToWLOSD(),
            false, true, SkyAll),
        Read("scaled-round-trip", "sky_scaled", "ScaledSky", skyScaled.ToWLOSD(), false, true, SkyAll),

        // 197-198 removes the ten and 206-210 puts a component back to zero.
        Read("scroll-off-x", "sky_default", "Scroll",
            WithKey(Body(skyDefault.ToWLOSD()), "enable_cloud_scroll", new OSDArray { false, true }),
            false, true, ["cloud_scroll_rate"]),
        Read("scroll-off-both", "sky_default", "Scroll",
            WithKey(Body(skyDefault.ToWLOSD()), "enable_cloud_scroll", new OSDArray { false, false }),
            false, true, ["cloud_scroll_rate"]),

        Read("body-not-a-map", "sky_default", "Body", OSD.FromInteger(5), false, true, SkyAll),
        // 194-195 reads cloud_scale through the Vector4 cast, so a three-wide
        // entry converts to zeros rather than to its own parts. The two
        // Vector2 slots are cloud_scroll_rate 196 and enable_cloud_scroll 206.
        Read("cloud-scale-three", "sky_default", "Scale",
            WithKey(Body(skyDefault.ToWLOSD()), "cloud_scale", new OSDArray { 301f, 302f, 303f }),
            false, true, ["cloud_scale"]),
        // A string in a Vector4 slot is the pin's FormatException at 182, so
        // the call throws before it records anything and the error alone is
        // the observation.
        Read("ambient-string", "sky_default", "Body",
            new OSDMap { ["ambient"] = "not a colour" }, false, true, []),
        Read("name-key-ignored", "sky_default", "ArgumentName",
            WithKey(Body(skyDefault.ToWLOSD()), "name", "FromTheMap"), false, true, ["name"]),
        // 206 declares the Vector2 explicitly rather than casting into the
        // field the way 196 does, and the asset form's cloud_scroll_rate case
        // above is the only other thing that reaches this operator.
        Read("enable-cloud-scroll-string", "sky_default", "Scroll",
            WithKey(Body(skyDefault.ToWLOSD()), "enable_cloud_scroll", "not booleans"),
            false, true, ["cloud_scroll_rate"]),
        // 222 multiplies the cast by 250 after the read, so a string that
        // answers 0 answers 0 here where a number would answer 250 times it.
        Read("star-brightness-bad-string", "sky_default", "Star",
            WithKey(Body(skyDefault.ToWLOSD()), "star_brightness", "not a number"),
            false, true, ["star_brightness"]),

        // The well-formed side of the same sixteen `Vector4 v4tmp` reads at
        // 182-221 and of the `sunlight_color` cast at 224. `ambient-string`
        // above records the throw and nothing else, so no read said what a
        // string those `Parse` accept answers; `blue-density-comma-split` is
        // the one that tells a four-component cast from a three-component one,
        // because `<1,000, 2,000>` splits on every comma into `1`, `000`, `2`
        // and `000` and the field then drops the `W`.
        Read("ambient-vector-string", "sky_default", "Vec",
            WithKey(Body(skyDefault.ToWLOSD()), "ambient", "<1, 1, 1, 1>"), false, true,
            ["ambient"]),
        // The four-wide cast is not the three-wide one with a fourth component.
        // Measured against the 1.2.9 assemblies over 2,015 texts, `Vector4.Parse`
        // drops everything from the first `>` on, splits the remainder on `,` and
        // requires exactly four parts, and does **not** stop the last component
        // at an ASCII space. Two spaces before a number is what tells that apart:
        // `Vector3.Parse` refuses `<1,  2,  3>` and reads `<1, 2, 3 4>` as three
        // components, while `Vector4.Parse` reads `<1,  2,  3,  4>` and refuses
        // `<1, 2, 3, 4 5>`. The port read all four through one rule and got both
        // of those backwards.
        Read("ambient-four-spaced", "sky_default", "Vec",
            WithKey(Body(skyDefault.ToWLOSD()), "ambient", "<1,  2,  3,  4>"), false, true,
            ["ambient"]),
        Read("blue-density-comma-split", "sky_default", "Vec",
            WithKey(Body(skyDefault.ToWLOSD()), "blue_density", "<1,000, 2,000>"), false, true,
            ["blue_density"]),
        Read("cloud-color-three-string", "sky_default", "Vec",
            WithKey(Body(skyDefault.ToWLOSD()), "cloud_color", "<1, 2, 3>"), false, true,
            ["cloud_color"]),
        // 224 assigns the cast straight to the four-wide field, so this one
        // keeps its `W` where the fifteen `v4tmp` reads above drop it.
        Read("sunlight-color-vector-string", "sky_default", "Vec",
            WithKey(Body(skyDefault.ToWLOSD()), "sunlight_color", "<0.25, 0.5, 0.75, 1>"),
            false, true, ["sunlight_color"]),
        // The refusing half of the same rule: a fifth component throws rather
        // than being dropped, where the quaternion cast at 437 reads the first
        // four and never looks at the rest.
        Read("sunlight-color-five-string", "sky_default", "Vec",
            WithKey(Body(skyDefault.ToWLOSD()), "sunlight_color", "<1, 2, 3, 4, 5>"),
            false, true, []),
        // 196-198 removes the ten afterwards, so the recorded pair is the
        // parsed one minus ten and shows the cast ran on the string.
        Read("cloud-scroll-rate-vector-string", "sky_default", "Scroll",
            WithKey(Body(skyDefault.ToWLOSD()), "cloud_scroll_rate", "<12, 13>"), false, true,
            ["cloud_scroll_rate"]),
    ];

    static List<object> WaterAssetCases(WaterData waterDefault, WaterData waterFixed) =>
    [
        Read("default-round-trip", "water_default", "RenamedWater", waterDefault.ToOSD(), true, false, WaterAll),
        Read("fixed-round-trip", "water_fixed", "FixedWater", waterFixed.ToOSD(), true, false, WaterAll),
        Read("empty-map", "water_default", "Empty", new OSDMap(), true, false, WaterAll),
        Read("normal-scale-string", "water_default", "Water",
            new OSDMap { ["normal_scale"] = "not a vector" }, true, false, ["norm_scale"]),
        // 114-117 cast to Vector2, the same helper the sky's cloud_scroll_rate
        // goes through, and the same two branches were unrecorded here.
        Read("wave-direction-string", "water_default", "Water",
            new OSDMap { ["wave1_direction"] = "not a direction" }, true, false, ["wave1_dir"]),
        Read("wave-direction-three", "water_default", "Water",
            new OSDMap { ["wave1_direction"] = new OSDArray { 301f, 302f, 303f } }, true, false,
            ["wave1_dir"]),
        // The same right length with a component that is not a number, which
        // the sky's cloud-scroll-rate-non-numbers asks of the other end of the
        // same operator. 114-117 is the read that reaches it from the asset
        // body, and 66-67 reaches it from the WindLight one, so one recorded
        // shape covers both.
        Read("wave-direction-non-numbers", "water_default", "Water",
            new OSDMap { ["wave1_direction"] = new OSDArray { "not a number", 302f } },
                true, false, ["wave1_dir"]),
        // 112-113 assign the float field straight from the OSD, the same cast
        // the sky's star_brightness goes through.
        Read("water-fog-density-string", "water_default", "Water",
            new OSDMap { ["water_fog_density"] = "not a number" }, true, false,
            ["water_fog_density"]),
        // 118-119 is the same OSD-to-UUID operator for the one id the water
        // frame has, and a binary carrying a UUID's own bytes answers
        // UUID.Zero there too.
        Read("transparent-texture-binary", "water_default", "Ids",
            new OSDMap
            {
                ["transparent_texture"] = new byte[]
                {
                    0x1d, 0xc1, 0x36, 0x8f, 0xe8, 0xfe, 0xf0, 0x2d,
                    0xa0, 0x8d, 0x9d, 0x9f, 0x11, 0xc1, 0xaf, 0x6b,
                },
            }, true, false, ["transp_texture"]),
        Read("name-key-ignored", "water_default", "ArgumentName",
            WithKey(Body(waterDefault.ToOSD()), "name", "FromTheMap"), true, false, ["name"]),
        // The well-formed side of 100-101 and 114-117, whose malformed side
        // `normal-scale-string` and `wave-direction-string` record.
        Read("normal-scale-vector-string", "water_default", "Water",
            new OSDMap { ["normal_scale"] = "<0.5, 0.5, 0.5>" }, true, false, ["norm_scale"]),
        Read("wave-direction-vector-string", "water_default", "Water",
            new OSDMap { ["wave1_direction"] = "<1, 2>" }, true, false, ["wave1_dir"]),
    ];

    static List<object> WaterWindlightCases(WaterData waterDefault, WaterData waterFixed) =>
    [
        Read("default-round-trip", "water_default", "DefaultWater", waterDefault.ToWLOSD(), true, true, WaterAll),
        Read("fixed-round-trip", "water_fixed", "FixedWater", waterFixed.ToWLOSD(), true, true, WaterAll),
        Read("body-not-a-map", "water_default", "Body", OSD.FromInteger(5), true, true, WaterAll),
        Read("norm-scale-string", "water_default", "Water",
            new OSDMap { ["normScale"] = "not a vector" }, true, true, ["norm_scale"]),
        // 59 reads `normalMap = map["normalMap"];` unconditionally, so a body
        // that does not carry the key reaches the operator with an OSD the map
        // has no value for. Both reads above throw before 59, so nothing else
        // in the recording answered that; this one key does.
        Read("windlight-one-key", "water_default", "Water",
            new OSDMap { ["blurMultiplier"] = 0.5f }, true, true, WaterAll),
        // 57 and 63-64 are the two widths this form uses: `normScale` is a
        // direct `Vector3` cast and `waterFogColor` a `Vector4` whose `W` the
        // `new Vector3` at 64 drops. `norm-scale-string` records the first one
        // throwing and nothing recorded the second, well formed or not.
        Read("norm-scale-vector-string", "water_default", "Water",
            WithKey(Body(waterDefault.ToWLOSD()), "normScale", "<0.25, 0.5, 0.75>"), true, true,
            ["norm_scale"]),
        Read("water-fog-color-vector-string", "water_default", "Water",
            WithKey(Body(waterDefault.ToWLOSD()), "waterFogColor", "<1, 2, 3, 4>"), true, true,
            ["water_fog_color"]),
        Read("water-fog-color-three-string", "water_default", "Water",
            WithKey(Body(waterDefault.ToWLOSD()), "waterFogColor", "<1, 2, 3>"), true, true,
            ["water_fog_color"]),
        Read("wave-dir-vector-string", "water_default", "Water",
            WithKey(Body(waterDefault.ToWLOSD()), "wave1Dir", "<3, 4>"), true, true,
            ["wave1_dir"]),
    ];
}
