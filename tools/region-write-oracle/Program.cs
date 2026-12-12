// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// Q616 (P5.13): region-info write observations from the pinned estate module,
// permissions gate, parser sniff and the client-stack parameter helpers. The
// row names these C# sites; every observation here runs the pin's own code.
//
// The observations run the pin's own code: EstateManagementModule's
// SetRegionInfobyCap (571-631) and its private EstateSetRegionInfoHandler
// (540-568) through reflection, DefaultPermissionsModule's
// CanIssueEstateCommand through Scene.Permissions, the OSD coercion methods
// on the assemblies the pin links (UtopiaSkye.OpenMetaverse.StructuredData
// 1.2.9, which the pin's Directory.Build.props references), and
// OSDParser.Deserialize's header sniff. The scene comes from the pin's own
// test harness (SceneHelpers.SetupScene), with a fresh RegionSettings before
// every case so each observation starts from the C# initialisers.
//
// generate writes fixtures/region-write/{cases.txt,digest.txt,revision.txt};
// verify recomputes and compares. The culture is pinned to en-US: the pin's
// String coercions parse under the current culture, and Ferroan always
// parses en-US (docs/found/Q616.md).

using System.Globalization;
using System.Reflection;
using System.Security.Cryptography;
using System.Text;
using Nini.Config;
using OpenMetaverse;
using OpenMetaverse.StructuredData;
using OpenSim.Framework;
using OpenSim.Region.CoreModules.World.Estate;
using OpenSim.Region.CoreModules.World.Permissions;
using OpenSim.Region.Framework.Interfaces;
using OpenSim.Region.Framework.Scenes;
using OpenSim.Tests.Common;

public static class Program
{
    static readonly UUID RegionId = UUID.Parse("00000000-0000-0000-0000-000000000074");
    static readonly UUID OwnerId = UUID.Parse("00000000-0000-0000-0000-00000000002a");
    static readonly UUID ManagerId = UUID.Parse("00000000-0000-0000-0000-00000000002b");
    static readonly UUID StrangerId = UUID.Parse("00000000-0000-0000-0000-00000000002c");
    static readonly UUID SomeUuid = UUID.Parse("00000000-0000-0000-0000-000000000001");

    /// One region, the real estate module under test and the real permissions
    /// module behind the gate. The estate module registers before any case
    /// runs; the scene's clients are none, so the fan-out and the save event
    /// the two write methods end with are the no-ops they are on a region no
    /// viewer has joined.
    sealed class World
    {
        public Scene Scene { get; }
        public EstateManagementModule Estate { get; }

        public World()
        {
            var helpers = new SceneHelpers();
            Scene = helpers.SetupScene("WriteFixture", RegionId, 1000, 1000);
            // The clamp's upper bound, the same 100 the Rust tables use.
            Scene.RegionInfo.AgentCapacity = 100;
            Scene.RegionInfo.EstateSettings.EstateOwner = OwnerId;
            Scene.RegionInfo.EstateSettings.EstateManagers = new[] { ManagerId };

            var permissions = new DefaultPermissionsModule();
            permissions.Initialise(new IniConfigSource());
            permissions.AddRegion(Scene);
            if (Scene.RequestModuleInterface<IPermissionsModule>() is not DefaultPermissionsModule)
                throw new InvalidOperationException("DefaultPermissionsModule did not register");

            var estate = new EstateManagementModule();
            estate.Initialise(new IniConfigSource());
            estate.AddRegion(Scene);
            if (Scene.RequestModuleInterface<IEstateModule>() is not EstateManagementModule)
                throw new InvalidOperationException("EstateManagementModule did not register");
            Estate = estate;
        }
    }

    public static int Main(string[] args)
    {
        CultureInfo.CurrentCulture = new CultureInfo("en-US");
        CultureInfo.CurrentUICulture = new CultureInfo("en-US");
        if (args.Length < 2 || (args[0] != "generate" && args[0] != "verify"))
        {
            Console.Error.WriteLine(
                "usage: RegionWriteOracle generate|verify <fixtures/region-write> --revision <sha>");
            return 2;
        }
        string action = args[0];
        string directory = Path.GetFullPath(args[1]);
        string revision = args.Length >= 4 && args[2] == "--revision" ? args[3] : "unknown";
        // The test scene's service connectors load plugin dlls by bare name,
        // which LoadFrom resolves from the working directory: this one. The
        // fixture path is absolute by then, so the switch is safe.
        Directory.SetCurrentDirectory(AppContext.BaseDirectory);

        var cases = new List<string>
        {
            "# Q616 region-write oracle: the pinned estate module, permissions gate,",
            "# OSD coercions and parser sniff. en-US culture pinned.",
            $"# pin {revision}",
        };
        World world;
        try
        {
            world = new World();
        }
        catch (Exception error)
        {
            Console.Error.WriteLine($"region-write: the fixture scene failed: {error}");
            return 1;
        }
        CoerceCases(cases);
        UnicodeCases(cases);
        Convert260Cases(cases);
        Param260Cases(cases);
        CapCases(cases, world);
        HandlerCases(cases, world);
        GateCases(cases, world);
        SniffCases(cases);

        string text = string.Join("\n", cases) + "\n";
        string digest = Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(text)))
            .ToLowerInvariant();
        Directory.CreateDirectory(directory);
        string casesPath = Path.Combine(directory, "cases.txt");
        string digestPath = Path.Combine(directory, "digest.txt");
        if (action == "generate")
        {
            File.WriteAllText(casesPath, text, new UTF8Encoding(false));
            File.WriteAllText(digestPath, digest + "\n", new UTF8Encoding(false));
            File.WriteAllText(
                Path.Combine(directory, "revision.txt"), revision + "\n", new UTF8Encoding(false));
            Console.WriteLine($"region-write: {cases.Count} lines, digest {digest}");
            return 0;
        }
        if (!File.Exists(casesPath) || !File.Exists(digestPath))
        {
            Console.Error.WriteLine($"region-write: fixture missing under {directory}");
            return 1;
        }
        string stored = File.ReadAllText(casesPath);
        string storedDigest = File.ReadAllText(digestPath).Trim();
        if (!stored.Equals(text, StringComparison.Ordinal) || storedDigest != digest)
        {
            Console.Error.WriteLine($"region-write: fixture differs, expected {digest}");
            string[] expectedLines = text.Split('\n');
            string[] storedLines = stored.Split('\n');
            for (int index = 0; index < Math.Max(expectedLines.Length, storedLines.Length); index++)
            {
                string expectedLine = index < expectedLines.Length ? expectedLines[index] : "<missing>";
                string storedLine = index < storedLines.Length ? storedLines[index] : "<missing>";
                if (!string.Equals(expectedLine, storedLine, StringComparison.Ordinal))
                {
                    Console.Error.WriteLine($"  line {index + 1}:");
                    Console.Error.WriteLine($"    expected: {expectedLine}");
                    Console.Error.WriteLine($"    stored:   {storedLine}");
                    break;
                }
            }
            return 1;
        }
        Console.WriteLine($"region-write: {digest} verified");
        return 0;
    }

    /// The ten fields both write methods touch, in the pin's assignment
    /// order, with the invariant culture for the double.
    static string Snapshot(RegionSettings settings) =>
        $"block_terraform={settings.BlockTerraform} block_fly={settings.BlockFly} " +
        $"allow_damage={settings.AllowDamage} allow_land_resell={settings.AllowLandResell} " +
        $"restrict_pushing={settings.RestrictPushing} allow_land_join_divide={settings.AllowLandJoinDivide} " +
        $"block_show_in_search={settings.BlockShowInSearch} agent_limit={settings.AgentLimit} " +
        $"object_bonus={settings.ObjectBonus.ToString("R", CultureInfo.InvariantCulture)} " +
        $"maturity={settings.Maturity}";

    static string Safe(Func<string> action)
    {
        try
        {
            return action();
        }
        catch (Exception error)
        {
            return $"EX:{error.GetType().Name}";
        }
    }

    static OSDMap MapOf(params (string Key, OSD Value)[] pairs)
    {
        var map = new OSDMap();
        foreach (var (key, value) in pairs)
        {
            map[key] = value;
        }
        return map;
    }

    static OSDArray MakeArray(params OSD[] values)
    {
        var array = new OSDArray();
        foreach (var value in values)
        {
            array.Add(value);
        }
        return array;
    }

    /// The coercion tables: AsBoolean, AsInteger and AsReal on every variant
    /// the pin's parsers can produce, called directly on the assemblies the
    /// pin links. Ferroan's osd_bool, osd_i32 and osd_f64 mirror these lines.
    static void CoerceCases(List<string> cases)
    {
        var oneEntryMap = new OSDMap();
        oneEntryMap["a"] = OSD.FromInteger(1);
        var oneElementArray = MakeArray(OSD.FromInteger(1));
        var epoch = new DateTime(1970, 1, 1, 0, 0, 0, DateTimeKind.Utc);

        (OSD Value, string Label)[] booleans =
        {
            (OSD.FromBoolean(true), "Boolean:true"),
            (OSD.FromBoolean(false), "Boolean:false"),
            (OSD.FromInteger(0), "Integer:0"),
            (OSD.FromInteger(1), "Integer:1"),
            (OSD.FromInteger(-3), "Integer:-3"),
            (OSD.FromReal(0.0), "Real:0"),
            (OSD.FromReal(2.5), "Real:2.5"),
            (OSD.FromReal(double.NaN), "Real:NaN"),
            (OSD.FromReal(-0.0), "Real:-0"),
            (OSD.FromString(""), "String:empty"),
            (OSD.FromString("0"), "String:0"),
            (OSD.FromString("false"), "String:false"),
            (OSD.FromString("FALSE"), "String:FALSE"),
            (OSD.FromString("yes"), "String:yes"),
            (OSD.FromString("true"), "String:true"),
            (OSD.FromString("False "), "String:False<space>"),
            (OSD.FromUUID(UUID.Parse("a3794f65-d89a-493e-935f-a84d4cb62320")), "UUID:non-nil"),
            (OSD.FromUUID(UUID.Zero), "UUID:nil"),
            (OSD.FromDate(new DateTime(2020, 1, 1, 5, 0, 0, DateTimeKind.Utc)), "Date"),
            (new OSDMap(), "Map:empty"),
            (oneEntryMap, "Map:one"),
            (new OSDArray(), "Array:empty"),
            (oneElementArray, "Array:one"),
            (OSD.FromBinary(new byte[] { 1 }), "Binary:one"),
            (OSD.FromBinary(new byte[0]), "Binary:empty"),
            (OSD.FromUri(new Uri("http://x/")), "URI"),
        };
        foreach (var (value, label) in booleans)
        {
            cases.Add($"coerce bool {label} -> {Safe(() => value.AsBoolean().ToString())}");
        }

        (OSD Value, string Label)[] integers =
        {
            (OSD.FromBoolean(true), "Boolean:true"),
            (OSD.FromBoolean(false), "Boolean:false"),
            (OSD.FromInteger(42), "Integer:42"),
            (OSD.FromInteger(-7), "Integer:-7"),
            (OSD.FromLong(long.MaxValue), "Long:max"),
            (OSD.FromLong(long.MinValue), "Long:min"),
            (OSD.FromReal(2.5), "Real:2.5"),
            (OSD.FromReal(-2.5), "Real:-2.5"),
            (OSD.FromReal(2.4), "Real:2.4"),
            (OSD.FromReal(3.5), "Real:3.5"),
            (OSD.FromReal(-3.5), "Real:-3.5"),
            (OSD.FromReal(0.5), "Real:0.5"),
            (OSD.FromReal(1.5), "Real:1.5"),
            (OSD.FromReal(-0.5), "Real:-0.5"),
            (OSD.FromReal(double.NaN), "Real:NaN"),
            (OSD.FromReal(1e300), "Real:1e300"),
            (OSD.FromReal(-1e300), "Real:-1e300"),
            (OSD.FromString("5"), "String:5"),
            (OSD.FromString("5.9"), "String:5.9"),
            (OSD.FromString("-3.2"), "String:-3.2"),
            (OSD.FromString("3.5"), "String:3.5"),
            (OSD.FromString("abc"), "String:abc"),
            (OSD.FromString(""), "String:empty"),
            (OSD.FromString("1e2"), "String:1e2"),
            (OSD.FromString(" 5 "), "String:<sp>5<sp>"),
            (OSD.FromString("1,000"), "String:1,000"),
            (OSD.FromString("1,00"), "String:1,00"),
            (OSD.FromString("1,000,"), "String:1,000,"),
            (OSD.FromString("1,,00"), "String:1,,00"),
            (OSD.FromString(",100"), "String:,100"),
            (OSD.FromString("NaN"), "String:NaN"),
            (OSD.FromString("Infinity"), "String:Infinity"),
            (OSD.FromString("-Infinity"), "String:-Infinity"),
            (OSD.FromString("infinity"), "String:infinity"),
            (OSD.FromString("Infinity "), "String:Infinity<space>"),
            (OSD.FromString("inf"), "String:inf"),
            (OSD.FromString("-NaN"), "String:-NaN"),
            (OSD.FromString("+NaN"), "String:+NaN"),
            (OSD.FromString("nAn"), "String:nAn"),
            (OSD.FromString("2147483648"), "String:2147483648"),
            (OSD.FromString("-2147483649"), "String:-2147483649"),
            (OSD.FromString("1e400"), "String:1e400"),
            (OSD.FromString("  +1,234.50  "), "String:<sp> +1,234.50<sp>"),
            // The whitespace outside the .NET skip set: `Double.TryParse`
            // under `Float | AllowThousands` fails on a leading or trailing
            // U+0085, U+00A0, U+2003 or U+3000, so the coercion answers 0 —
            // the review's cap-path failing case, where the pin's clamp then
            // takes the capacity itself.
            (OSD.FromString("\u00A05"), "String:<nbsp>5"),
            (OSD.FromString("5\u00A0"), "String:5<nbsp>"),
            (OSD.FromString("\u30005"), "String:<ideo>5"),
            // The trailing sign: `NumberStyles.Float` carries
            // `AllowLeadingSign` but not `AllowTrailingSign`, so the
            // cap's coercion refuses what the decimal parse takes.
            (OSD.FromString("5-"), "String:5-"),
            (OSD.FromString("1.5-"), "String:1.5-"),
            // The two set members the unicode rows measure only on the
            // Convert forms, and the two rejects above's family members:
            // the coercion path's own view of U+000B, U+000C, U+0085 and
            // U+2003.
            (OSD.FromString("\u000B5"), "String:<vtab>5"),
            (OSD.FromString("\u000C5"), "String:<ff>5"),
            (OSD.FromString("\u00855"), "String:<nel>5"),
            (OSD.FromString("\u20035"), "String:<emsp>5"),
            // The symbol retry the review's FIX measures: when the number
            // grammar fails, .NET retries the culture's symbol words on
            // `value.Trim()`, the Unicode white set, with one optional
            // leading sign. en-US `NaNSymbol` is `NaN` in any case and
            // `PositiveInfinitySymbol` is U+221E, so the padded NaN parses
            // (and floors to 0 like every NaN, which a failed parse also
            // answers) and the infinity symbol saturates the cast; the
            // `Infinity` and `inf` words above are not the en-US symbols
            // and stay 0.
            (OSD.FromString("\u00A0NaN"), "String:<nbsp>NaN"),
            (OSD.FromString("\u221E"), "String:<infty>"),
            (OSD.FromString("-\u221E"), "String:-<infty>"),
            (OSD.FromBinary(new byte[] { 0x00, 0x01, 0x00, 0x00 }), "Binary:00010000"),
            (OSD.FromBinary(new byte[] { 0xFF, 0xFF, 0xFF, 0xFF }), "Binary:FFFFFFFF"),
            (OSD.FromBinary(new byte[] { 1, 2 }), "Binary:short"),
            (OSD.FromBinary(new byte[0]), "Binary:empty"),
            (OSD.FromDate(new DateTime(1970, 1, 2, 0, 0, 0, DateTimeKind.Utc)), "Date:1970-01-02"),
            (OSD.FromDate(new DateTime(1969, 12, 31, 0, 0, 0, DateTimeKind.Utc)), "Date:pre-epoch"),
            (OSD.FromDate(epoch.AddSeconds(4294967295)), "Date:uint-max-seconds"),
            (OSD.FromDate(epoch.AddSeconds(4294967296)), "Date:one-past-uint-max"),
            (OSD.FromDate(epoch.AddSeconds(-86400)), "Date:one-day-before"),
            (MakeArray(OSD.FromInteger(0), OSD.FromInteger(1), OSD.FromInteger(0), OSD.FromInteger(0x10)), "Array4:00010010"),
            (MakeArray(OSD.FromInteger(9)), "Array1"),
            (MakeArray(OSD.FromInteger(300), OSD.FromInteger(0), OSD.FromInteger(0), OSD.FromInteger(0)), "Array4:wrap300"),
            (MakeArray(OSD.FromInteger(-1), OSD.FromInteger(0), OSD.FromInteger(0), OSD.FromInteger(0)), "Array4:neg1"),
            (MakeArray(OSD.FromInteger(0), OSD.FromBinary(new byte[] { 1 }), OSD.FromInteger(0), OSD.FromInteger(0)), "Array4:throwing-element"),
            (MakeArray(OSD.FromBinary(new byte[] { 1 }), OSD.FromInteger(0), OSD.FromInteger(0)), "Array3:throwing-first"),
            (OSD.FromUUID(SomeUuid), "UUID"),
            (new OSDMap(), "Map"),
            (OSD.FromUri(new Uri("http://x/")), "URI"),
        };
        foreach (var (value, label) in integers)
        {
            cases.Add($"coerce int {label} -> {Safe(() => value.AsInteger().ToString(CultureInfo.InvariantCulture))}");
        }

        (OSD Value, string Label)[] reals =
        {
            (OSD.FromBoolean(true), "Boolean:true"),
            (OSD.FromBoolean(false), "Boolean:false"),
            (OSD.FromInteger(3), "Integer:3"),
            (OSD.FromInteger(-2), "Integer:-2"),
            (OSD.FromReal(1.5), "Real:1.5"),
            (OSD.FromReal(0.0), "Real:0"),
            (OSD.FromReal(double.NaN), "Real:NaN"),
            (OSD.FromReal(double.PositiveInfinity), "Real:Infinity"),
            (OSD.FromString("1.5"), "String:1.5"),
            (OSD.FromString("2"), "String:2"),
            (OSD.FromString("abc"), "String:abc"),
            (OSD.FromString(""), "String:empty"),
            (OSD.FromString("1e3"), "String:1e3"),
            // The word forms and the overflow form on the real side: the
            // integer rows answer 0 for the words, and the real coercion's
            // styles are not yet measured here.
            (OSD.FromString("Infinity"), "String:Infinity"),
            (OSD.FromString("-Infinity"), "String:-Infinity"),
            (OSD.FromString("NaN"), "String:NaN"),
            (OSD.FromString("-NaN"), "String:-NaN"),
            (OSD.FromString("nan"), "String:nan"),
            (OSD.FromString("inf"), "String:inf"),
            (OSD.FromString("1e400"), "String:1e400"),
            (OSD.FromString("1,000"), "String:1,000"),
            (OSD.FromString(" +1,234.50  "), "String:<sp> +1,234.50<sp>"),
            (OSD.FromString("\u00A05"), "String:<nbsp>5"),
            (OSD.FromString("\u30005"), "String:<ideo>5"),
            (OSD.FromString("5-"), "String:5-"),
            (OSD.FromString("1.5-"), "String:1.5-"),
            (OSD.FromString("\u000B5"), "String:<vtab>5"),
            (OSD.FromString("\u000C5"), "String:<ff>5"),
            (OSD.FromString("\u00855"), "String:<nel>5"),
            (OSD.FromString("\u20035"), "String:<emsp>5"),
            // The symbol retry on the real side, the review's FIX: when the
            // grammar fails, .NET retries the culture's symbol words on
            // `value.Trim()`, every `char.IsWhiteSpace` character, minus one
            // optional leading sign, matched against en-US `NaNSymbol` (`NaN`,
            // any case) and `PositiveInfinitySymbol` (U+221E, signed). A
            // U+00A0- or U+3000-padded NaN parses where the grammar's own white
            // set refuses the same padding on a number (the `<nbsp>5` row
            // above), the sign must sit beside the symbol (the `-<nbsp>nan`
            // row fails: interior white is not trimmed twice), and neither
            // symbol concatenates. The words `Infinity` and `inf` above are
            // not the en-US symbols. The (260) path is untouched:
            // `Convert.ToDecimal` and `Convert.ToInt16` throw on every one of
            // these (measured for this round).
            (OSD.FromString("\u00A0NaN"), "String:<nbsp>NaN"),
            (OSD.FromString("NaN\u3000"), "String:NaN<ideo>"),
            (OSD.FromString("\u00A0-nan"), "String:<nbsp>-nan"),
            (OSD.FromString("-\u00A0nan"), "String:-<nbsp>nan"),
            (OSD.FromString("\u221E"), "String:<infty>"),
            (OSD.FromString("-\u221E"), "String:-<infty>"),
            (OSD.FromString("+\u221E"), "String:+<infty>"),
            (OSD.FromString("\u00A0\u221E"), "String:<nbsp><infty>"),
            (OSD.FromString("\u221E\u221E"), "String:<infty><infty>"),
            (OSD.FromLong(7), "Long:7"),
            (OSD.FromBinary(new byte[] { 1, 2, 3, 4 }), "Binary"),
            (OSD.FromDate(new DateTime(1970, 1, 2, 0, 0, 0, DateTimeKind.Utc)), "Date"),
            (OSD.FromUUID(SomeUuid), "UUID"),
            (new OSDMap(), "Map"),
            (OSD.FromUri(new Uri("http://x/")), "URI"),
        };
        foreach (var (value, label) in reals)
        {
            cases.Add($"coerce real {label} -> {Safe(() => value.AsReal().ToString("R", CultureInfo.InvariantCulture))}");
        }
    }

    /// The Unicode digit rows, measured on both paths that meet them: the
    /// (260) conversion's Convert calls — `Convert.ToInt16(Convert.ToDecimal(s,
    /// Culture.NumberFormatInfo))` for the agent limit, `(float)Convert.ToDecimal(s,
    /// Culture.NumberFormatInfo)` for the bonus and `Convert.ToInt16(s)` for the
    /// mature level, under the en-US culture the run pins — and the OSD String
    /// overrides' `Double.TryParse` behind the cap's coercions. Ferroan's
    /// scanners are ASCII-only; these rows settle whether that matches the
    /// pinned runtime.
    static void UnicodeCases(List<string> cases)
    {
        var culture = CultureInfo.GetCultureInfo("en-US");
        void Row(string name, Func<string> action) => cases.Add($"unicode {name} -> {Safe(action)}");

        Row("Convert.ToDecimal fullwidth-12", () =>
            Convert.ToDecimal("１２", culture.NumberFormat).ToString("R", CultureInfo.InvariantCulture));
        Row("Convert.ToDecimal arabic-indic-20", () =>
            Convert.ToDecimal("٢٠", culture.NumberFormat).ToString("R", CultureInfo.InvariantCulture));
        Row("Convert.ToInt16 nested fullwidth-12", () =>
            Convert.ToInt16(Convert.ToDecimal("１２", culture.NumberFormat)).ToString(CultureInfo.InvariantCulture));
        Row("Convert.ToInt16 single arabic-indic-20", () =>
            Convert.ToInt16("٢٠").ToString(CultureInfo.InvariantCulture));
        Row("Convert.ToInt16 single arabic-indic-123", () =>
            Convert.ToInt16("١٢٣").ToString(CultureInfo.InvariantCulture));
        Row("Convert.ToInt16 mixed ascii-fullwidth", () =>
            Convert.ToInt16("2０").ToString(CultureInfo.InvariantCulture));
        Row("OSD AsInteger fullwidth-12", () =>
            OSD.FromString("１２").AsInteger().ToString(CultureInfo.InvariantCulture));
        Row("OSD AsReal arabic-indic-20", () =>
            OSD.FromString("٢٠").AsReal().ToString("R", CultureInfo.InvariantCulture));
        Row("OSD AsInteger arabic-indic-20", () =>
            OSD.FromString("٢٠").AsInteger().ToString(CultureInfo.InvariantCulture));

        // The whitespace the .NET number parsers skip is U+0009-U+000D and
        // U+0020 only: a leading or trailing U+0085, U+00A0, U+2003 or
        // U+3000 makes `Convert.ToDecimal`, the single-argument
        // `Convert.ToInt16` and the `Double.TryParse` behind the OSD
        // coercions fail, while the two ASCII controls the set carries
        // parse. These are the measurements docs/found/Q616.md's trim
        // assumption rested on; the (260) and cap rows above and in the
        // coerce tables pin the same set on the paths the write runs.
        Row("Convert.ToDecimal nbsp-5", () =>
            Convert.ToDecimal("\u00A05", culture.NumberFormat).ToString("R", CultureInfo.InvariantCulture));
        Row("Convert.ToDecimal 5-nbsp", () =>
            Convert.ToDecimal("5\u00A0", culture.NumberFormat).ToString("R", CultureInfo.InvariantCulture));
        Row("Convert.ToDecimal ideo-5", () =>
            Convert.ToDecimal("\u30005", culture.NumberFormat).ToString("R", CultureInfo.InvariantCulture));
        Row("Convert.ToDecimal nel-5", () =>
            Convert.ToDecimal("\u00855", culture.NumberFormat).ToString("R", CultureInfo.InvariantCulture));
        Row("Convert.ToDecimal emsp-5", () =>
            Convert.ToDecimal("\u20035", culture.NumberFormat).ToString("R", CultureInfo.InvariantCulture));
        Row("Convert.ToInt16 single ideo-20", () =>
            Convert.ToInt16("\u300020").ToString(CultureInfo.InvariantCulture));
        Row("Convert.ToInt16 single nbsp-20", () =>
            Convert.ToInt16("\u00A020").ToString(CultureInfo.InvariantCulture));
        Row("Convert.ToInt16 single vtab-5", () =>
            Convert.ToInt16("\u000B5").ToString(CultureInfo.InvariantCulture));
        Row("Convert.ToInt16 single ff-5", () =>
            Convert.ToInt16("\u000C5").ToString(CultureInfo.InvariantCulture));
        Row("OSD AsInteger nbsp-5", () =>
            OSD.FromString("\u00A05").AsInteger().ToString(CultureInfo.InvariantCulture));
        Row("OSD AsReal nbsp-5", () =>
            OSD.FromString("\u00A05").AsReal().ToString("R", CultureInfo.InvariantCulture));
        Row("OSD AsReal ideo-5", () =>
            OSD.FromString("\u30005").AsReal().ToString("R", CultureInfo.InvariantCulture));
    }

    /// The (260) conversion tables the Rust conversion tests mirror, through
    /// the same Convert calls the pin makes at `LLClientView.cs` 11036-11038:
    /// parameter 4's `Convert.ToInt16(Convert.ToDecimal(s, NumberFormatInfo))`
    /// (the round comes before the range check, ties to even), parameter 5's
    /// `(float)Convert.ToDecimal(s, NumberFormatInfo)` and parameter 6's
    /// `Convert.ToInt16(s)`. The culture is the en-US the run pins. A row
    /// that throws records `EX:<Type>`.
    static void Convert260Cases(List<string> cases)
    {
        var culture = CultureInfo.GetCultureInfo("en-US");
        // The label escapes the whitespace the trim rows carry, including
        // the codepoints outside the set the .NET parsers skip, so a fixture
        // line names its input without an invisible character in it.
        string Label(string s) => s
            .Replace("\\", "\\\\")
            .Replace("\t", "\\t")
            .Replace("\n", "\\n")
            .Replace("\r", "\\r")
            .Replace("\u000B", "\\u000B")
            .Replace("\u000C", "\\u000C")
            .Replace("\u0085", "\\u0085")
            .Replace("\u00A0", "\\u00A0")
            .Replace("\u2003", "\\u2003")
            .Replace("\u3000", "\\u3000")
            .Replace("\u221E", "<infty>");

        // Parameter 4: the nested Convert pair, the i16 boundary set with
        // the range rows the conversion's tests carry beyond it, and the
        // four runs the conversion's doc names as range throws — the
        // nested form records every one of them throwing, and the float
        // form below that the first of them parses (1.23e28 fits the
        // decimal maximum) while the other three throw at the parse.
        foreach (var s in new[]
        {
            "100", "20", "32767", "32768", "-32768", "-32769", "32767.6",
            "32767.5", "32767.4", "32767.4999", "-32768.5", "-32768.4",
            "-32768.6", "-32767.5", "32766.6", "-32767.6",
            "40000", "-40000", "2147483647", "2147483648", "1000000,000000",
            "79228162514264337593543950335",
            "12345678901234567890123456789.5", "340282350000000000000000000000",
            "99999999999999999999999999999", "79228162514264337593543950336",
        })
        {
            cases.Add($"convert260 int16(decimal [{Label(s)}]) -> {Safe(() =>
                Convert.ToInt16(Convert.ToDecimal(s, culture.NumberFormat))
                    .ToString(CultureInfo.InvariantCulture))}");
        }

        // The grammar of the nested parse, the rows the conversion's doc
        // and tests fix: group commas wherever a digit came before them
        // in the integer part, the point forms, the trim and sign rules,
        // the fraction digits past the 28th, the comma run that parses
        // into an i16 overflow, and the format rejects.
        foreach (var s in new[]
        {
            "1,000", "1,00", "10,00", "1,000,", "1,,00", "1,2,3", "5,,",
            "0,0", "+5,", "+5,000.5", "+5",
            "5.", ".5", "-.5", "0.", "+.5", "1.5", "5.55", "5.9",
            "00.50", "007", "-007", "-0",
            " 12 ", "\t5", "5\n",
            "1.00000000000000000000000000001", "0.00000000000000000000000000001",
            "1,000,000",
            ",100", "+,100", "-,100", ",5", ",,5", "1.000,5", "1,000.5,",
            ".", "1.5.5", "1.2.3", "", " ", "--1", "+-1", "+", "-", "1e2",
            ".,", "abc",
        })
        {
            cases.Add($"convert260 int16(decimal [{Label(s)}]) -> {Safe(() =>
                Convert.ToInt16(Convert.ToDecimal(s, culture.NumberFormat))
                    .ToString(CultureInfo.InvariantCulture))}");
        }

        // The trailing sign: `NumberStyles.Number` carries
        // `AllowTrailingSign`, so a sign may follow the digits — with the
        // style's white on either side of it — when no leading sign was
        // read. The rows pin where it parses, where the doubled or
        // misplaced sign throws, and the rounding the i16 channel shows
        // (`1.5-` is -1.5, which `ToInt16` rounds to -2).
        foreach (var s in new[]
        {
            "5-", "20-", "5+", " 5- ", "5 -", "5- ", "5 - ", " 5 -",
            "1.5-", "1,000-", "5.-", "-5-", "+5+", "5-5", "- 5-", "5--",
            "5 - -", "-5 -", "5 - 5", "5 5",
        })
        {
            cases.Add($"convert260 int16(decimal [{Label(s)}]) -> {Safe(() =>
                Convert.ToInt16(Convert.ToDecimal(s, culture.NumberFormat))
                    .ToString(CultureInfo.InvariantCulture))}");
        }

        // Parameter 5: the float cast of the decimal parse, the table's
        // parses and its two overflow throws.
        foreach (var s in new[]
        {
            "1.5", "2.0", "-0.5", "0.1", "16777217", "0.0000001",
            "1.0000000000000000000000000001", "0.30000000000000004",
            "12345678901234567890", "79228162514264337593543950335",
            "-79228162514264337593543950335", "340282350000000000000000000000",
            "12345678901234567890123456789.5",
            "99999999999999999999999999999", "79228162514264337593543950336",
        })
        {
            cases.Add($"convert260 float-decimal [{Label(s)}] -> {Safe(() =>
                ((float)Convert.ToDecimal(s, culture.NumberFormat))
                    .ToString("R", CultureInfo.InvariantCulture))}");
        }

        // The trailing sign on the float channel: the same parse, widened
        // to f32 (`(float)(-1.5)` is -1.5, the i16 channel's -2 above).
        foreach (var s in new[] { "5-", "1.5-", "5+", " 5- ", "-5-", "1,000-" })
        {
            cases.Add($"convert260 float-decimal [{Label(s)}] -> {Safe(() =>
                ((float)Convert.ToDecimal(s, culture.NumberFormat))
                    .ToString("R", CultureInfo.InvariantCulture))}");
        }

        // The exact decimal the parse produces, for the runs whose digits
        // pass the 96-bit coefficient or the 28-digit scale: the rounding
        // rule the i16 and f32 channels cannot show. A row that throws
        // records EX:<Type>.
        foreach (var s in new[]
        {
            "12345678901234567890123456789.5",
            "12345678901234567890123456788.5",
            "1234567890123456789012345678.95",
            "79228162514264337593543950335.5",
            "79228162514264337593543950335.4",
            "1.00000000000000000000000000006",
            "340282350000000000000000000000.5",
            "12345678901234567890123456789.123456789012345678901234567890123456789",
            "12345678901234567890123456789.59999999999999999999999999999",
            "1.49999999999999999999999999995",
            "1.00000000000000000000000000005000000000",
            "79228162514264337593543950335.00000000000000000000000000001",
            "7922816251426433759354395033.70000000000000000000000000001",
        })
        {
            cases.Add($"convert260 decimal [{Label(s)}] -> {Safe(() =>
                Convert.ToDecimal(s, culture.NumberFormat).ToString(CultureInfo.InvariantCulture))}");
        }

        // The trailing sign on the exact decimal: the value the parse keeps,
        // which the i16 and f32 channels round above.
        foreach (var s in new[] { "5-", "1.5-", "5+", " 5- ", "1,000-", "5.-" })
        {
            cases.Add($"convert260 decimal [{Label(s)}] -> {Safe(() =>
                Convert.ToDecimal(s, culture.NumberFormat).ToString(CultureInfo.InvariantCulture))}");
        }

        // Parameter 6: the single-argument Convert.ToInt16, the parses with
        // their trim, the format rejects and the overflow set.
        foreach (var s in new[]
        {
            "20", " 20 ", "+20", "-20", "32767", "-32768", "007", "\t5",
            "5\n", "5 ", " 5",
        })
        {
            cases.Add($"convert260 int16 [{Label(s)}] -> {Safe(() =>
                Convert.ToInt16(s).ToString(CultureInfo.InvariantCulture))}");
        }
        foreach (var s in new[]
        {
            "1,000", "0x10", "twenty", "", "   ", "5.0", ".", "-", "+", "5.9",
            "1e2", "１２", "٢٠", "2０", "32768", "-32769",
            "9223372036854775807", "9223372036854775808",
            "1" + new string('0', 40),
        })
        {
            cases.Add($"convert260 int16 [{Label(s)}] -> {Safe(() =>
                Convert.ToInt16(s).ToString(CultureInfo.InvariantCulture))}");
        }

        // The trailing sign and the whitespace outside the .NET skip set on
        // the paths that must refuse them. Parameter 6's
        // `Convert.ToInt16(string)` runs `NumberStyles.Integer`, which
        // carries no `AllowTrailingSign`, and every parser here skips only
        // U+0009-U+000D and U+0020, so a leading or trailing U+0085,
        // U+00A0, U+2003 or U+3000 fails the grammar while the two ASCII
        // controls the set carries (U+000B, U+000C) parse. The decimal
        // parser takes the trailing sign, the rows above pin it.
        foreach (var s in new[]
        {
            "5-", " 5- ", "5 -", "\u300020", "\u00A020", "\u200320",
            "\u000B5", "\u000C5",
        })
        {
            cases.Add($"convert260 int16 [{Label(s)}] -> {Safe(() =>
                Convert.ToInt16(s).ToString(CultureInfo.InvariantCulture))}");
        }
        foreach (var s in new[] { "\u00A05", "5\u00A0", "\u30005" })
        {
            cases.Add($"convert260 int16(decimal [{Label(s)}]) -> {Safe(() =>
                Convert.ToInt16(Convert.ToDecimal(s, culture.NumberFormat))
                    .ToString(CultureInfo.InvariantCulture))}");
        }
        foreach (var s in new[] { "\u00A05", "\u30005" })
        {
            cases.Add($"convert260 float-decimal [{Label(s)}] -> {Safe(() =>
                ((float)Convert.ToDecimal(s, culture.NumberFormat))
                    .ToString("R", CultureInfo.InvariantCulture))}");
        }

        // The cap's symbol words on the (260) paths. The coercion's
        // `Double.TryParse` retries them on the Unicode trim when the number
        // grammar fails; none of the three `Convert` forms has a symbol
        // fallback, so each throws where the coercion now answers a number.
        // These rows are what keeps the retry a cap-only change: a parameter
        // carrying one of them posts nothing, as `set_region_info_rejects`
        // asserts for all five on all three parameters.
        foreach (var s in new[] { "\u221E", "-\u221E", "+\u221E", "NaN", "\u00A0NaN" })
        {
            cases.Add($"convert260 int16(decimal [{Label(s)}]) -> {Safe(() =>
                Convert.ToInt16(Convert.ToDecimal(s, culture.NumberFormat))
                    .ToString(CultureInfo.InvariantCulture))}");
            cases.Add($"convert260 int16 [{Label(s)}] -> {Safe(() =>
                Convert.ToInt16(s).ToString(CultureInfo.InvariantCulture))}");
            cases.Add($"convert260 float-decimal [{Label(s)}] -> {Safe(() =>
                ((float)Convert.ToDecimal(s, culture.NumberFormat))
                    .ToString("R", CultureInfo.InvariantCulture))}");
        }
    }

    /// The two client-stack helpers the (260) parameter decodes run through:
    /// OpenMetaverse's Utils.BytesToString (UtilsConversions.cs 1894-1902, in
    /// the UtopiaSkye.OpenMetaverse assembly the pin links) and
    /// LLClientView's private static convertParamStringToBool
    /// (LLClientView.cs 6491-6500), reached by reflection because the method
    /// is private. The byte rows pin the single trailing NUL drop, the kept
    /// embedded NULs, the UTF-8 decode and the per-byte replacement of
    /// invalid sequences; the bool rows pin the exact comparison against
    /// "1", "y", "yes" and "t" in any casing, with no trimming.
    static void Param260Cases(List<string> cases)
    {
        string Show(string text) => text
            .Replace("\\", "\\\\")
            .Replace("\t", "\\t")
            .Replace("\n", "\\n")
            .Replace("\r", "\\r")
            .Replace("\0", "\\0");

        var byteCases = new (string Label, byte[] Bytes)[]
        {
            ("", Array.Empty<byte>()),
            ("\\0", new byte[] { 0 }),
            ("a\\0", Encoding.UTF8.GetBytes("a\0")),
            ("a\\0\\0", Encoding.UTF8.GetBytes("a\0\0")),
            ("a\\0b", Encoding.UTF8.GetBytes("a\0b")),
            ("éü", Encoding.UTF8.GetBytes("éü")),
            ("\\xff\\xfeA", new byte[] { 0xff, 0xfe, 0x41 }),
        };
        foreach (var (label, bytes) in byteCases)
        {
            cases.Add($"param260 bytes [{label}] -> \"{Show(Utils.BytesToString(bytes))}\"");
        }

        var convert = typeof(OpenSim.Region.ClientStack.LindenUDP.LLClientView)
            .GetMethod("convertParamStringToBool", BindingFlags.NonPublic | BindingFlags.Static);
        if (convert is null)
        {
            throw new InvalidOperationException(
                "the pin's LLClientView has no private static convertParamStringToBool");
        }
        foreach (var text in new[]
        {
            "1", "Y", "y", "YES", "Yes", "T", "t", "TRUE", "True", "true",
            "0", "yes ", "", "  y", "2", "TRUE ",
        })
        {
            cases.Add($"param260 bool [{Show(text)}] -> {Safe(() =>
                ((bool)convert.Invoke(null, new object[] { Encoding.UTF8.GetBytes(text) }))
                    .ToString())}");
        }
    }

    /// One case of the real `SetRegionInfobyCap`: a fresh `RegionSettings`,
    /// the map, the call, and the settings after it. A coercion that throws
    /// escapes the method with the earlier assignments in place, which is
    /// the snapshot below, and Ferroan's model-only write mirrors.
    static void CapCases(List<string> cases, World world)
    {
        void Cap(string name, OSDMap map)
        {
            world.Scene.RegionInfo.RegionSettings = new RegionSettings();
            string outcome;
            try
            {
                bool ok = world.Estate.SetRegionInfobyCap(map);
                outcome = $"returned={ok} throw=none {Snapshot(world.Scene.RegionInfo.RegionSettings)}";
            }
            catch (Exception error)
            {
                outcome = $"returned=- throw={error.GetType().Name} {Snapshot(world.Scene.RegionInfo.RegionSettings)}";
            }
            cases.Add($"cap {name} -> {outcome}");
        }

        Cap("fresh-empty", MapOf());
        Cap("full", MapOf(
            ("block_terraform", OSD.FromBoolean(true)),
            ("block_fly", OSD.FromBoolean(true)),
            ("allow_damage", OSD.FromBoolean(true)),
            ("allow_land_resell", OSD.FromBoolean(false)),
            ("agent_limit", OSD.FromInteger(40)),
            ("prim_bonus", OSD.FromReal(1.5)),
            ("sim_access", OSD.FromInteger(20)),
            ("restrict_pushobject", OSD.FromBoolean(true)),
            ("allow_parcel_changes", OSD.FromBoolean(true)),
            ("block_parcel_search", OSD.FromBoolean(true))));

        foreach (int value in new[] { -2147483648, -5, 0, 1, 2, 40, 100, 101, 2147483647 })
        {
            Cap($"clamp-agent_limit-{value}", MapOf(("agent_limit", OSD.FromInteger(value))));
        }
        foreach (int value in new[] { -2147483648, -1, 0, 13, 14, 21, 22, 100, 2147483647 })
        {
            Cap($"bucket-sim_access-{value}", MapOf(("sim_access", OSD.FromInteger(value))));
        }

        // The coercions through the walk, where the clamp or the bucket does
        // not hide the converted value.
        Cap("walk-agent_limit-string-5.9", MapOf(("agent_limit", OSD.FromString("5.9"))));
        Cap("walk-agent_limit-real-3.5", MapOf(("agent_limit", OSD.FromReal(3.5))));
        Cap("walk-agent_limit-binary-4", MapOf(("agent_limit", OSD.FromBinary(new byte[] { 0, 1, 0, 0 }))));
        Cap("walk-agent_limit-date", MapOf(("agent_limit", OSD.FromDate(new DateTime(1970, 1, 2, 0, 0, 0, DateTimeKind.Utc)))));
        Cap("walk-agent_limit-array4", MapOf(("agent_limit", MakeArray(OSD.FromInteger(0), OSD.FromInteger(0), OSD.FromInteger(1), OSD.FromInteger(0)))));
        Cap("walk-prim_bonus-string-1e3", MapOf(("prim_bonus", OSD.FromString("1e3"))));
        Cap("walk-prim_bonus-real-2.5", MapOf(("prim_bonus", OSD.FromReal(2.5))));
        Cap("walk-prim_bonus-string-abc", MapOf(("prim_bonus", OSD.FromString("abc"))));
        Cap("walk-block_terraform-string-False-space", MapOf(("block_terraform", OSD.FromString("False "))));
        Cap("walk-block_terraform-real-NaN", MapOf(("block_terraform", OSD.FromReal(double.NaN))));
        Cap("walk-block_terraform-URI", MapOf(("block_terraform", OSD.FromUri(new Uri("http://x/")))));
        Cap("walk-sim_access-string-21", MapOf(("sim_access", OSD.FromString("21"))));
        // The review's failing case end to end: a cap body whose prim_bonus
        // is a U+00A0-padded NaN. The walk takes `tmp.AsReal()`
        // (EstateManagementModule.cs 604-605) and the pin stores
        // ObjectBonus NaN, where a grammar-only parse stored 0.
        Cap("walk-prim_bonus-string-nbsp-NaN", MapOf(("prim_bonus", OSD.FromString("\u00A0NaN"))));
        // The follow-up's infinity symbol through the walk: sim_access's
        // AsInteger saturates to int.MaxValue and the bucket takes
        // maturity 2; prim_bonus stores Infinity (the snapshot's R format
        // prints both under the invariant culture).
        Cap("walk-sim_access-string-infinity", MapOf(("sim_access", OSD.FromString("\u221E"))));
        Cap("walk-prim_bonus-string-infinity", MapOf(("prim_bonus", OSD.FromString("\u221E"))));

        // The throws: the short binary and the array element that coerces to
        // one. The snapshot shows the keys assigned before the escape.
        Cap("throw-agent_limit-binary-short", MapOf(("agent_limit", OSD.FromBinary(new byte[] { 1, 2 }))));
        Cap("throw-agent_limit-array-element", MapOf(("agent_limit", MakeArray(OSD.FromInteger(0), OSD.FromBinary(new byte[] { 1 }), OSD.FromInteger(0), OSD.FromInteger(0)))));
        Cap("throw-sim_access-binary-short", MapOf(("sim_access", OSD.FromBinary(new byte[] { 1, 2, 3 }))));
        // The walk order between the two throwing keys: prim_bonus (6th) is
        // assigned before sim_access (7th) throws, and restrict_pushobject
        // (8th) is never reached. A walk that ordered the two throwing keys
        // the other way would leave object_bonus at its fresh value.
        Cap("order-prim_bonus-before-sim_access-throw", MapOf(
            ("prim_bonus", OSD.FromReal(2.0)),
            ("sim_access", OSD.FromBinary(new byte[] { 1, 2, 3 })),
            ("restrict_pushobject", OSD.FromBoolean(true))));
        Cap("partial-throw", MapOf(
            ("block_terraform", OSD.FromBoolean(true)),
            ("agent_limit", OSD.FromBinary(new byte[] { 1, 2 })),
            ("prim_bonus", OSD.FromReal(2.0)),
            ("sim_access", OSD.FromInteger(20)),
            ("restrict_pushobject", OSD.FromBoolean(true))));
    }

    /// The private `EstateSetRegionInfoHandler` (540-568), the (260) write's
    /// destination, through reflection: the assignments, the clamp, the
    /// bucket and the `blockLandResell` negation the handler applies to the
    /// nine converted parameters.
    static void HandlerCases(List<string> cases, World world)
    {
        MethodInfo method = typeof(EstateManagementModule).GetMethod(
            "EstateSetRegionInfoHandler", BindingFlags.NonPublic | BindingFlags.Instance);
        if (method == null)
        {
            throw new InvalidOperationException("EstateSetRegionInfoHandler was not found");
        }

        void Handler(
            string name,
            bool blockTerraform,
            bool noFly,
            bool allowDamage,
            bool blockLandResell,
            int maxAgents,
            float objectBonusFactor,
            int matureLevel,
            bool restrictPushObject,
            bool allowParcelChanges)
        {
            world.Scene.RegionInfo.RegionSettings = new RegionSettings();
            string outcome;
            try
            {
                method.Invoke(world.Estate, new object[]
                {
                    blockTerraform, noFly, allowDamage, blockLandResell, maxAgents,
                    objectBonusFactor, matureLevel, restrictPushObject, allowParcelChanges,
                });
                outcome = Snapshot(world.Scene.RegionInfo.RegionSettings);
            }
            catch (Exception error)
            {
                outcome = $"EX:{(error is TargetInvocationException inner ? inner.InnerException : error)?.GetType().Name}";
            }
            cases.Add($"handler {name} -> {outcome}");
        }

        Handler("identity", true, false, true, false, 100, 1.5f, 20, true, false);
        Handler("block_land_resell_true", true, false, true, true, 100, 1.5f, 20, true, false);
        Handler("max_agents_1", true, false, true, false, 1, 1.5f, 20, true, false);
        Handler("max_agents_0", true, false, true, false, 0, 1.5f, 20, true, false);
        Handler("max_agents_negative", true, false, true, false, -5, 1.5f, 20, true, false);
        Handler("max_agents_101", true, false, true, false, 101, 1.5f, 20, true, false);
        Handler("mature_13", true, false, true, false, 100, 1.5f, 13, true, false);
        Handler("mature_14", true, false, true, false, 100, 1.5f, 14, true, false);
        Handler("mature_21", true, false, true, false, 100, 1.5f, 21, true, false);
        Handler("mature_22", true, false, true, false, 100, 1.5f, 22, true, false);
        Handler("object_bonus_0.1", true, false, true, false, 100, 0.1f, 20, true, false);
        Handler("object_bonus_2.5", true, false, true, false, 100, 2.5f, 20, true, false);
    }

    /// The gate both write paths ask with `ownerCommand` false
    /// (`DispatchRegionInfo.cs` 30, `LLClientView.cs` 11031), through the
    /// real permissions module the scene registers.
    static void GateCases(List<string> cases, World world)
    {
        cases.Add($"gate owner -> {world.Scene.Permissions.CanIssueEstateCommand(OwnerId, false)}");
        cases.Add($"gate manager -> {world.Scene.Permissions.CanIssueEstateCommand(ManagerId, false)}");
        cases.Add($"gate stranger -> {world.Scene.Permissions.CanIssueEstateCommand(StrangerId, false)}");
        cases.Add($"gate nil -> {world.Scene.Permissions.CanIssueEstateCommand(UUID.Zero, false)}");
    }

    /// The pin's header sniff, on the forms it compares ordinally, on the
    /// pin's own serialized bodies, and on the fallbacks. Ferroan's
    /// parse_body mirrors the routing these lines record.
    static void SniffCases(List<string> cases)
    {
        var map = new OSDMap();
        map["a"] = OSD.FromInteger(1);
        map["b"] = OSD.FromInteger(2);
        map["c"] = OSD.FromInteger(3);

        void Sniff(string name, byte[] body)
        {
            string outcome;
            try
            {
                OSD value = OSDParser.Deserialize(new MemoryStream(body));
                outcome = $"parsed={value.Type}";
            }
            catch (Exception error)
            {
                outcome = $"EX:{error.GetType().Name}";
            }
            cases.Add($"sniff {name} -> {outcome}");
        }

        void Header(string name, byte[] body, int take)
        {
            string text = Encoding.UTF8.GetString(body, 0, Math.Min(take, body.Length));
            cases.Add($"sniff-header {name} -> {text.Replace("\n", "\\n")}");
        }

        byte[] binary = OSDParser.SerializeLLSDBinary(map, true);
        byte[] binaryUnframed = OSDParser.SerializeLLSDBinary(map, false);
        byte[] notation = OSDParser.SerializeLLSDNotationToBytes(map, true);
        byte[] notationUnframed = OSDParser.SerializeLLSDNotationToBytes(map, false);
        Header("binary-framed", binary, 24);
        Header("notation-framed", notation, 24);

        Sniff("llsd-root", "<llsd><map><key>a</key><integer>1</integer></map></llsd>"u8.ToArray());
        Sniff("xml-decl", "<?xml version=\"1.0\"?>\n<llsd><map><key>a</key><integer>1</integer></map></llsd>"u8.ToArray());
        Sniff("llsd-xml-prolog", "<? llsd/xml?>\n<llsd><map><key>a</key><integer>1</integer></map></llsd>"u8.ToArray());
        Sniff("notation-framed", notation);
        Sniff("notation-unframed", notationUnframed);
        Sniff("notation-spaced-header", Splice("<? llsd/notation ?>\n", notationUnframed));
        Sniff("binary-framed", binary);
        Sniff("binary-unframed", binaryUnframed);
        Sniff("binary-spaced-header", Splice("<? llsd/binary ?>\n", binaryUnframed));
        Sniff("json", "{\"a\": 1, \"b\": 2, \"c\": 3}"u8.ToArray());
        Sniff("garbage", "not llsd at all"u8.ToArray());
        Sniff("short", "<lls"u8.ToArray());
        Sniff("upper-case", "<LLSD><map></map></LLSD>"u8.ToArray());
        Sniff("empty", Array.Empty<byte>());

        static byte[] Splice(string header, byte[] payload)
        {
            var bytes = new List<byte>(Encoding.UTF8.GetByteCount(header) + payload.Length);
            bytes.AddRange(Encoding.UTF8.GetBytes(header));
            bytes.AddRange(payload);
            return bytes.ToArray();
        }
    }
}