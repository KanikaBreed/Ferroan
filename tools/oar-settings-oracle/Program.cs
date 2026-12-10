// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// The Q222 observation: the settings branch of the OAR walk over the pinned
// Tranquillity assemblies. Each case builds a scratch simulator scene the way
// Scene.Init leaves one (a SQLite-backed simulation data service, a live
// RegionSettings object with its OnSave hook, an estate object), seeds the
// stored rows, loads one or more `settings/` members through
// HandleLoadOarConsoleCommand and dumps what the load changed: the in-memory
// settings, the stored settings row, the environment row and version, the
// estate row, the handshake counts of two viewers and which archive log lines
// appeared. The cache id is new on every load (UUID.Random), so it is folded
// to "changed from the seeded row" booleans instead of being recorded.
//
// The case scenes get distinct locations, one per case, because
// SetSimulatorScenes matches archived regions to simulator scenes by
// location and every scene of every earlier case is still registered.

using System.Globalization;
using System.IO.Compression;
using System.Reflection;
using System.Text;
using System.Text.Json;
using Nini.Config;
using OpenMetaverse;
using OpenSim.Data.Model.Region;
using OpenSim.Data.SQLite;
using OpenSim.Framework;
using OpenSim.Framework.Serialization.External;
using SpawnPoint = OpenSim.Framework.SpawnPoint;
using OpenSim.Region.ClientStack.LindenCaps;
using OpenSim.Region.CoreModules.World.Archiver;
using OpenSim.Region.CoreModules.World.Estate;
using OpenSim.Region.CoreModules.World.LightShare;
using OpenSim.Region.CoreModules.World.Terrain;
using OpenSim.Region.Framework.Interfaces;
using OpenSim.Region.Framework.Scenes;
using OpenSim.Services.Interfaces;
using OpenSim.Tests.Common;
using OpenSim.Tests.Common.Mock;

namespace Ferroan.OarSettingsOracle;

static class Program
{
    static readonly UUID RegionId = new("00000000-0000-0000-0000-000000000222");
    static readonly UUID OriginalId = new("11111111-2222-4333-8444-555555555555");
    static readonly UUID MemberTelehub = new("abcdef01-2345-6789-abcd-ef0123456789");
    const int CreationTime = 1700000000;
    const int SeedEnvVersion = 5;

    static int Main(string[] args)
    {
        var enUs = CultureInfo.GetCultureInfo("en-US");
        CultureInfo.CurrentCulture = enUs;
        CultureInfo.CurrentUICulture = enUs;
        CultureInfo.DefaultThreadCurrentCulture = enUs;
        CultureInfo.DefaultThreadCurrentUICulture = enUs;
        // SceneHelpers loads service plugins by relative filename; `dotnet run`
        // leaves the working directory at the repository root.
        Directory.SetCurrentDirectory(AppContext.BaseDirectory);

        if (args.Length != 4 || args[0] is not ("generate" or "verify") || args[2] != "--revision"
            || args[3].Length != 40 || !args[3].All(Uri.IsHexDigit))
        {
            Console.Error.WriteLine("usage: OarSettingsOracle generate|verify <directory> --revision <40 hex>");
            return 2;
        }

        string path = Path.Combine(Path.GetFullPath(args[1]), "load.json");
        var cases = new List<object>();
        int index = 0;

        string allFields = Member(
            General(
                Scalar("AllowDamage", "true") + Scalar("AllowLandResell", "false")
                + Scalar("AllowLandJoinDivide", "false") + Scalar("BlockFly", "true")
                + Scalar("BlockLandShowInSearch", "true") + Scalar("BlockTerraform", "true")
                + Scalar("DisableCollisions", "true") + Scalar("DisablePhysics", "true")
                + Scalar("DisableScripts", "true") + Scalar("MaturityRating", "7")
                + Scalar("RestrictPushing", "true") + Scalar("AgentLimit", "55")
                + Scalar("ObjectBonus", "1,250.5"))
            + Ground(
                Scalar("Texture1", "12345678-90ab-cdef-1234-567890abcdef")
                + Scalar("Texture2", "12345678-90ab-cdef-1234-567890abcdea")
                + Scalar("Texture3", "12345679-90ab-cdef-1234-567890abcdef")
                + Scalar("Texture4", "12345678-90ab-cdfe-1234-567890abcdef")
                + Scalar("PBR1", "11111111-2222-4333-8444-555555555555")
                + Scalar("PBR2", "11111111-2222-4333-8444-555555555556")
                + Scalar("PBR3", "11111111-2222-4333-8444-555555555557")
                + Scalar("PBR4", "11111111-2222-4333-8444-555555555558")
                + Scalar("ElevationLowSW", "12.5") + Scalar("ElevationLowNW", "13.5")
                + Scalar("ElevationLowSE", "14.5") + Scalar("ElevationLowNE", "15.5")
                + Scalar("ElevationHighSW", "62.5") + Scalar("ElevationHighNW", "63.5")
                + Scalar("ElevationHighSE", "64.5") + Scalar("ElevationHighNE", "65.5"))
            + Terrain(
                Scalar("WaterHeight", "30") + Scalar("TerrainRaiseLimit", "120")
                + Scalar("TerrainLowerLimit", "-120") + Scalar("UseEstateSun", "false")
                + Scalar("FixedSun", "true") + Scalar("SunPosition", "1.25"))
            + "  <Telehub>\n"
            + $"    <TelehubObject>{MemberTelehub}</TelehubObject>\n"
            + "    <SpawnPoint>128,0,10</SpawnPoint>\n"
            + "    <SpawnPoint>1,2,3</SpawnPoint>\n"
            + "  </Telehub>\n"
            + "  <Environment>\n"
            + "    <data>&lt;? llsd/notation ?&gt;'day_length':i14400</data>\n"
            + "  </Environment>\n"
            + "  <Estate>\n"
            + "    <AllowDirectTeleport>true</AllowDirectTeleport>\n"
            + "    <AllowEnvironmentOverride>true</AllowEnvironmentOverride>\n"
            + "  </Estate>\n");

        string emptySections = Member(General("") + Ground("") + Terrain(""));

        cases.Add(Observe(index++, new CaseSpec(
            "all-fields", false, SingleControl(), [Settings("all-fields", allFields)],
            Estate: true, EnvVersion: SeedEnvVersion)));

        cases.Add(Observe(index++, new CaseSpec(
            "empty-sections", false, SingleControl(), [Settings("empty", emptySections)],
            Estate: true, EnvVersion: SeedEnvVersion)));

        cases.Add(Observe(index++, new CaseSpec(
            "environment-self-closing", false, SingleControl(),
            [Settings("self-closing", Member(General("") + Ground("") + Terrain("") + "  <Environment/>\n"))],
            Estate: true, EnvVersion: SeedEnvVersion)));

        cases.Add(Observe(index++, new CaseSpec(
            "environment-empty-data", false, SingleControl(),
            [Settings("empty-data", Member(General("") + Ground("") + Terrain("")
                + "  <Environment>\n    <data></data>\n  </Environment>\n"))],
            Estate: true, EnvVersion: SeedEnvVersion)));

        cases.Add(Observe(index++, new CaseSpec(
            "environment-unparseable", false, SingleControl(),
            [Settings("unparseable", Member(General("") + Ground("") + Terrain("")
                + "  <Environment>\n    <data>nonsense</data>\n  </Environment>\n"))],
            Estate: true, EnvVersion: SeedEnvVersion)));

        cases.Add(Observe(index++, new CaseSpec(
            "environment-array", false, SingleControl(),
            [Settings("array", Member(General("") + Ground("") + Terrain("")
                + "  <Environment>\n    <data>&lt;? llsd/notation ?&gt;[i1,i2,i3]</data>\n  </Environment>\n"))],
            Estate: true, EnvVersion: SeedEnvVersion)));

        cases.Add(Observe(index++, new CaseSpec(
            "parse-fail-then-good", false, SingleControl(),
            [
                new CaseMember("settings/broken.xml", "<not-settings", null),
                Settings("good", Member(General(Scalar("AllowDamage", "true")) + Ground("") + Terrain(""))),
            ],
            Estate: true, EnvVersion: SeedEnvVersion)));

        cases.Add(Observe(index++, new CaseSpec(
            "unknown-paired-element", false, SingleControl(),
            [Settings("unknown-paired", Member(
                General("    <Foo>x</Foo>\n" + Scalar("AllowDamage", "true")) + Ground("") + Terrain("")))],
            Estate: true, EnvVersion: SeedEnvVersion)));

        cases.Add(Observe(index++, new CaseSpec(
            "unknown-empty-element", false, SingleControl(),
            [Settings("unknown-empty", Member(
                General("    <Foo/>\n" + Scalar("AllowDamage", "true")) + Ground("") + Terrain("")))],
            Estate: true, EnvVersion: SeedEnvVersion)));

        cases.Add(Observe(index++, new CaseSpec(
            "compact-member", false, SingleControl(),
            [new CaseMember("settings/compact.xml",
                "<RegionSettings><General><AllowDamage>true</AllowDamage></General>"
                + "<GroundTextures></GroundTextures><Terrain></Terrain></RegionSettings>", null)],
            Estate: true, EnvVersion: SeedEnvVersion)));

        // The writer stores member bytes as UTF-8; the reader decodes ASCII, so
        // the infinity sign reaches the parser as three question marks.
        cases.Add(Observe(index++, new CaseSpec(
            "non-ascii-infinity", false, SingleControl(),
            [new CaseMember("settings/infinity.xml", null, Encoding.UTF8.GetBytes(
                Member(General(Scalar("AllowDamage", "true")) + Ground("")
                    + Terrain(Scalar("WaterHeight", "∞")))))],
            Estate: true, EnvVersion: SeedEnvVersion)));

        cases.Add(Observe(index++, new CaseSpec(
            "non-ascii-nan", false, SingleControl(),
            [new CaseMember("settings/nan.xml", null, Encoding.UTF8.GetBytes(
                Member(General("") + Ground("") + Terrain(Scalar("WaterHeight", "NaN")))))],
            Estate: true, EnvVersion: SeedEnvVersion)));

        cases.Add(Observe(index++, new CaseSpec(
            "clamps", false, SingleControl(),
            [Settings("clamps", Member(
                General("")
                + Ground(Scalar("ElevationLowSW", "-5000") + Scalar("ElevationHighNE", "99999"))
                + Terrain(Scalar("WaterHeight", "NaN") + Scalar("TerrainRaiseLimit", "99999")
                    + Scalar("TerrainLowerLimit", "-99999"))))],
            Estate: true, EnvVersion: SeedEnvVersion)));

        cases.Add(Observe(index++, new CaseSpec(
            "estate-merge", false, SingleControl(),
            [Settings("estate-merge", Member(General("") + Ground("") + Terrain("")
                + "  <Estate>\n    <AllowDirectTeleport>true</AllowDirectTeleport>\n"
                + "    <AllowEnvironmentOverride>true</AllowEnvironmentOverride>\n  </Estate>\n"))],
            Estate: true, EnvVersion: SeedEnvVersion)));

        cases.Add(Observe(index++, new CaseSpec(
            "estate-partial-failure", false, SingleControl(),
            [Settings("estate-partial", Member(General("") + Ground("") + Terrain("")
                + "  <Estate>\n    <AllowDirectTeleport>true</AllowDirectTeleport>\n"
                + "    <AllowEnvironmentOverride>maybe</AllowEnvironmentOverride>\n  </Estate>\n"))],
            Estate: true, EnvVersion: SeedEnvVersion)));

        cases.Add(Observe(index++, new CaseSpec(
            "no-estate-row", false, SingleControl(),
            [Settings("no-estate", Member(General("") + Ground("") + Terrain("")
                + "  <Estate>\n    <AllowDirectTeleport>false</AllowDirectTeleport>\n  </Estate>\n"))],
            Estate: false, EnvVersion: SeedEnvVersion)));

        cases.Add(Observe(index++, new CaseSpec(
            "merge-flag", true, SingleControl(),
            [Settings("merge-skip", Member(General(Scalar("AllowDamage", "true")) + Ground("") + Terrain("")))],
            Estate: true, EnvVersion: SeedEnvVersion)));

        string firstOfTwo = Member(
            General(Scalar("AgentLimit", "55") + Scalar("AllowDamage", "true"))
            + Ground("") + Terrain("")
            + "  <Environment>\n    <data>&lt;? llsd/notation ?&gt;'day_length':i14400</data>\n  </Environment>\n");
        string secondOfTwo = Member(
            General(Scalar("AgentLimit", "66") + Scalar("AllowDamage", "false"))
            + Ground("") + Terrain("")
            + "  <Environment>\n    <data>&lt;? llsd/notation ?&gt;'day_length':i28800</data>\n  </Environment>\n");
        cases.Add(Observe(index++, new CaseSpec(
            "two-members", false, SingleControl(),
            [Settings("first", firstOfTwo), Settings("second", secondOfTwo)],
            Estate: true, EnvVersion: SeedEnvVersion)));

        cases.Add(Observe(index++, new CaseSpec(
            "null-scene", false, MultiControl(),
            [Settings("null-scene", Member(General(Scalar("AllowDamage", "true")) + Ground("") + Terrain("")))],
            Estate: true, EnvVersion: SeedEnvVersion)));

        cases.Add(Observe(index++, new CaseSpec(
            "texture-zero", false, SingleControl(),
            [Settings("texture-zero", Member(General("")
                + Ground(Scalar("Texture1", "00000000-0000-0000-0000-000000000000")
                    + Scalar("PBR1", "00000000-0000-0000-0000-000000000000"))
                + Terrain("")))],
            Estate: true, EnvVersion: SeedEnvVersion)));

        // The pin's own writer, then the load of its output.
        var roundTripSource = new RegionSettings
        {
            RegionUUID = RegionId,
            AgentLimit = 66,
            AllowDamage = true,
            ObjectBonus = 2.25,
            WaterHeight = 33,
            Maturity = 5,
            TelehubObject = MemberTelehub,
            Sandbox = true,
            Elevation1SW = 21,
            Elevation2SW = 71,
        };
        roundTripSource.AddSpawnPoint(new SpawnPoint { Yaw = 5, Pitch = 6, Distance = 7 });
        roundTripSource.AddSpawnPoint(new SpawnPoint { Yaw = 8, Pitch = 9, Distance = 10 });
        var roundTripEnvironment = ViewerEnvironment.FromOSDString("<? llsd/notation ?>{'day_length':i14400}");
        var roundTripEstate = new EstateSettings { AllowDirectTeleport = true, AllowEnvironmentOverride = false };
        string roundTripXml = RegionSettingsSerializer.Serialize(
            roundTripSource, roundTripEnvironment, roundTripEstate);
        cases.Add(Observe(index++, new CaseSpec(
            "serialize-round-trip", false, SingleControl(),
            [Settings("round-trip", roundTripXml)],
            Estate: true, EnvVersion: SeedEnvVersion)));

        cases.Add(Observe(index++, new CaseSpec(
            "junk-after-terrain", false, SingleControl(),
            [Settings("junk", Member(General(Scalar("AllowDamage", "true")) + Ground("") + Terrain("")
                + "junk\n  <Telehub>\n    <TelehubObject>" + MemberTelehub + "</TelehubObject>\n  </Telehub>\n"))],
            Estate: true, EnvVersion: SeedEnvVersion)));

        // A bare water and sky frame: every SkyData and WaterData field keeps
        // its C# initializer, and DayCycle.ToOSD writes the frames — water
        // first, then sky — into the stored row, defaults included.
        cases.Add(Observe(index++, new CaseSpec(
            "sky-water-frames", false, SingleControl(),
            [Settings("sky-water-frames", Member(General("") + Ground("") + Terrain("")
                + "  <Environment>\n    <data>&lt;? llsd/notation ?&gt;{'day_cycle':{'name':'f','frames':{'w1':{'type':'water'},'s1':{'type':'sky'}},'tracks':[[],[],[],[],[]]},'day_length':i14400}</data>\n  </Environment>\n"))],
            Estate: true, EnvVersion: SeedEnvVersion)));

        // A frames entry that is not a map: `tracks` lands inside `frames`,
        // the pin's `as OSDMap` answers null, `v.TryGetValue` throws, the
        // catch in `FromOSDString` answers null, and `StoreOnRegion(null)`
        // removes the row and resets the counter — while the member itself
        // still parses, applies and shakes hands.
        cases.Add(Observe(index++, new CaseSpec(
            "frames-entry-not-a-map", false, SingleControl(),
            [Settings("frames-entry-not-a-map", Member(General("") + Ground("") + Terrain("")
                + "  <Environment>\n    <data>&lt;? llsd/notation ?&gt;{'day_cycle':{'frames':{'s1':{'type':'sky','absorption_config':[{'constant_term':r1,'exp_scale':r2,'exp_term':r3,'linear_term':r4,'width':r5},{'constant_term':r6,'exp_scale':r7,'exp_term':r8,'linear_term':r9,'width':r10}],'mie_config':[{'anisotropy':r0.25,'constant_term':r1,'exp_scale':r2,'exp_term':r3,'linear_term':r4,'width':r5}]},'tracks':[[],[],[],[],[]]}},'day_length':i7200}</data>\n  </Environment>\n"))],
            Estate: true, EnvVersion: SeedEnvVersion)));

        // Explicit coefficients: both absorption_config elements parse into
        // abscoefA (the double-parse quirk), abscoefB keeps its defaults, the
        // mie element replaces the default, and a cycle without a name key
        // stores the DayCycle branch.
        cases.Add(Observe(index++, new CaseSpec(
            "frame-coefficients", false, SingleControl(),
            [Settings("frame-coefficients", Member(General("") + Ground("") + Terrain("")
                + "  <Environment>\n    <data>&lt;? llsd/notation ?&gt;{'day_cycle':{'frames':{'s1':{'type':'sky','absorption_config':[{'constant_term':r1,'exp_scale':r2,'exp_term':r3,'linear_term':r4,'width':r5},{'constant_term':r6,'exp_scale':r7,'exp_term':r8,'linear_term':r9,'width':r10}],'mie_config':[{'anisotropy':r0.25,'constant_term':r1,'exp_scale':r2,'exp_term':r3,'linear_term':r4,'width':r5}]}},'tracks':[[],[],[],[],[]]},'day_length':i7200}</data>\n  </Environment>\n"))],
            Estate: true, EnvVersion: SeedEnvVersion)));

        // The review round's two FIXes, recorded at the pin.

        // A walk error after a settings member. The archive ends 100 bytes
        // into the next member's header, so the walk reads and applies the
        // settings member above, then fails reading the truncated header.
        // Pin10 applies each member inline in the walk loop, so the stored
        // rows, the environment, the estate and the handshake all stand when
        // the walk aborts, and the tail is skipped by the catch's return.
        cases.Add(Observe(index++, new CaseSpec(
            "truncated-tail", false, SingleControl(),
            [Settings("first", Member(
                General(Scalar("AllowDamage", "True") + Scalar("AgentLimit", "55"))
                + Ground(Scalar("Texture1", "12345678-90ab-cdef-1234-567890abcdef"))
                + Terrain(Scalar("WaterHeight", "30"))))],
            Estate: true, EnvVersion: SeedEnvVersion, TarCut: true)));

        // The reader's node stream. A comment directly after a case's end
        // tag costs the pin's loop one Read, and the element after the
        // comment is parsed; a stream that hid the comment would step over
        // that element instead.
        cases.Add(Observe(index++, new CaseSpec(
            "comment-between-cases", false, SingleControl(),
            [Settings("comment-between-cases", Member(
                General(Scalar("AllowDamage", "True") + "    <!--x-->"
                    + Scalar("BlockFly", "True"))
                + Ground("") + Terrain("")))],
            Estate: true, EnvVersion: SeedEnvVersion)));

        // A comment after the last case's end tag, before </General>: the
        // loop still stops at General's end element, the member applies and
        // the Telehub loads.
        cases.Add(Observe(index++, new CaseSpec(
            "comment-before-section-end", false, SingleControl(),
            [Settings("comment-before-section-end", Member(
                General(Scalar("AllowDamage", "True") + "    <!--x-->")
                + Ground(Scalar("Texture1", "12345678-90ab-cdef-1234-567890abcdef"))
                + Terrain(Scalar("WaterHeight", "30"))
                + "  <Telehub>\n    <TelehubObject>" + MemberTelehub
                + "</TelehubObject>\n  </Telehub>\n"))],
            Estate: true, EnvVersion: SeedEnvVersion)));

        // A comment right after the section start tag: ReadStartElement
        // steps over it and the loop parses both cases.
        cases.Add(Observe(index++, new CaseSpec(
            "comment-after-section-start", false, SingleControl(),
            [Settings("comment-after-section-start", Member(
                General("    <!--x-->\n" + Scalar("AllowDamage", "True")
                    + Scalar("BlockFly", "True"))
                + Ground("") + Terrain("")))],
            Estate: true, EnvVersion: SeedEnvVersion)));

        // A comment between sections, at ReadStartElement's position: the
        // next required section still loads.
        cases.Add(Observe(index++, new CaseSpec(
            "comment-between-sections", false, SingleControl(),
            [Settings("comment-between-sections", Member(
                General(Scalar("AllowDamage", "True"))
                + "  <!--x-->\n"
                + Ground(Scalar("Texture1", "12345678-90ab-cdef-1234-567890abcdef"))
                + Terrain(Scalar("WaterHeight", "30"))))],
            Estate: true, EnvVersion: SeedEnvVersion)));

        // '&#160;' between Terrain and Telehub: a Text node to XmlTextReader,
        // not whitespace, so all three IsStartElement checks answer false at
        // it and the Telehub stays unloaded while the member itself applies.
        cases.Add(Observe(index++, new CaseSpec(
            "nbsp-before-telehub", false, SingleControl(),
            [Settings("nbsp-before-telehub", Member(
                General(Scalar("AllowDamage", "True"))
                + Ground("") + Terrain("")
                + "  &#160;\n  <Telehub>\n    <TelehubObject>" + MemberTelehub
                + "</TelehubObject>\n  </Telehub>\n"))],
            Estate: true, EnvVersion: SeedEnvVersion)));

        // A comment before Telehub: IsStartElement steps over it and loads
        // the section.
        cases.Add(Observe(index++, new CaseSpec(
            "comment-before-telehub", false, SingleControl(),
            [Settings("comment-before-telehub", Member(
                General(Scalar("AllowDamage", "True"))
                + Ground("") + Terrain("")
                + "  <!--x-->\n  <Telehub>\n    <TelehubObject>" + MemberTelehub
                + "</TelehubObject>\n  </Telehub>\n"))],
            Estate: true, EnvVersion: SeedEnvVersion)));

        // A processing instruction before Telehub: the same step-over.
        cases.Add(Observe(index++, new CaseSpec(
            "pi-before-telehub", false, SingleControl(),
            [Settings("pi-before-telehub", Member(
                General(Scalar("AllowDamage", "True"))
                + Ground("") + Terrain("")
                + "  <?pi d?>\n  <Telehub>\n    <TelehubObject>" + MemberTelehub
                + "</TelehubObject>\n  </Telehub>\n"))],
            Estate: true, EnvVersion: SeedEnvVersion)));

        // '&#160;' before a required section: ReadStartElement throws on the
        // Text node, the member fails to parse and nothing is applied.
        cases.Add(Observe(index++, new CaseSpec(
            "nbsp-before-required-section", false, SingleControl(),
            [Settings("nbsp-required", Member(
                "  &#160;\n" + General(Scalar("AllowDamage", "True"))
                    + Ground("") + Terrain("")))],
            Estate: true, EnvVersion: SeedEnvVersion)));

        // A comment directly against a case's end tag, with no text node
        // between the two. ReadElementContentAsString leaves the reader on the
        // comment, the loop's next Read steps over it and parses the element
        // after; a stream that hides the comment leaves that element in the
        // slot the loop's first Read discards, and the case is never parsed.
        // The writer-indented cases cannot show this — their whitespace text
        // absorbs the discard either way — so the adjacency is the point.
        cases.Add(Observe(index++, new CaseSpec(
            "comment-adjacent-to-case-end", false, SingleControl(),
            [Settings("comment-adjacent", Member(
                General("    <AllowDamage>True</AllowDamage><!--x--><BlockFly>True</BlockFly>\n")
                    + Ground("") + Terrain("")))],
            Estate: true, EnvVersion: SeedEnvVersion)));

        // The same shape with a processing instruction, which the reader
        // returns as its own node named after its target.
        cases.Add(Observe(index++, new CaseSpec(
            "pi-adjacent-to-case-end", false, SingleControl(),
            [Settings("pi-adjacent", Member(
                General("    <AllowDamage>True</AllowDamage><?pi d?><BlockFly>True</BlockFly>\n")
                    + Ground("") + Terrain("")))],
            Estate: true, EnvVersion: SeedEnvVersion)));

        var fixture = new { revision = args[3], cases };
        string json = JsonSerializer.Serialize(
            fixture,
            new JsonSerializerOptions { WriteIndented = true, PropertyNamingPolicy = JsonNamingPolicy.CamelCase })
            .ReplaceLineEndings("\n") + "\n";

        if (args[0] == "generate")
        {
            Directory.CreateDirectory(Path.GetDirectoryName(path)!);
            File.WriteAllText(path, json);
        }
        else if (!File.Exists(path))
        {
            Console.Error.WriteLine($"oar-settings: missing fixture {path}");
            return 1;
        }
        else
        {
            // The comparison reads the whole file, so the read is bounded before it
            // allocates: the expected text's UTF-8 bytes, plus the most `ReplaceLineEndings`
            // could add back - one byte for every line ending the file wrote as CRLF - plus
            // one more. A document that compares equal can therefore never be refused for its
            // length, and an oversized one is never read whole. One open stream and a running
            // total, so a file that grows underneath the read is stopped at the bound too.
            // `tools/script-oracle`'s `SameBytes` carries the same bound for the same
            // comparison; this `verify` read a whole candidate file before comparing it, which
            // is the shape the oracle-tooling lesson names.
            long cap = Encoding.UTF8.GetByteCount(json) + CountLineEndings(json) + 1;
            string stored;
            string refusal;
            if (!ReadFixture(path, cap, out stored, out refusal))
            {
                Console.Error.WriteLine($"oar-settings: fixture {path} {refusal}");
                return 1;
            }
            if (stored != json)
            {
                Console.Error.WriteLine("oar-settings: fixture differs from the Pin10 observation");
                return 1;
            }
        }

        Console.WriteLine($"oar-settings: {cases.Count} cases {args[0]} passed");
        return 0;
    }

    /// <summary>
    /// The line endings <paramref name="text"/> carries, which is the most a file could gain
    /// back by writing each of them as CRLF - the expansion `ReplaceLineEndings` undoes, so a
    /// document that compares equal is never longer in bytes than the cap allows.
    /// </summary>
    static int CountLineEndings(string text)
    {
        int n = 0;
        foreach (char c in text)
        {
            if (c == '\n') n++;
        }
        return n;
    }

    /// <summary>
    /// The text at <paramref name="path"/> with its line endings normalised the way `verify`
    /// normalises them, or false with <paramref name="refusal"/> when the file is past
    /// <paramref name="cap"/> bytes and is therefore never read whole. It reads through one
    /// open stream and a `StreamReader`, which is the decode `File.ReadAllText` applies -
    /// UTF-8, with a leading byte order mark taken as the mark's and not the document's - and
    /// it stops at the bound however the file grows underneath it.
    /// </summary>
    static bool ReadFixture(string path, long cap, out string text, out string refusal)
    {
        text = null;
        refusal = null;
        try
        {
            using var file = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read);
            if (file.Length > cap)
            {
                refusal = $"is {file.Length} bytes, past the {cap}-byte verification cap";
                return false;
            }
            using var reader = new StreamReader(file, Encoding.UTF8, true);
            var builder = new StringBuilder();
            var buffer = new char[1 << 16];
            long read = 0;
            int n;
            while ((n = reader.Read(buffer, 0, buffer.Length)) > 0)
            {
                read += n;
                if (read > cap)
                {
                    refusal = $"grew past the {cap}-character verification cap while it was read";
                    return false;
                }
                builder.Append(buffer, 0, n);
            }
            text = builder.ToString().ReplaceLineEndings("\n");
            return true;
        }
        catch (IOException e)
        {
            refusal = $"could not be read: {e.Message}";
            return false;
        }
        catch (UnauthorizedAccessException e)
        {
            refusal = $"could not be read: {e.Message}";
            return false;
        }
    }

    sealed record CaseMember(string Path, string Text, byte[] Bytes);

    sealed record CaseSpec(string Name, bool Merge, string Control, CaseMember[] Members,
        bool Estate, int EnvVersion, bool TarCut = false);

    static CaseMember Settings(string name, string xml) =>
        new($"settings/{name}.xml", xml, null);

    static string SingleControl() =>
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n"
        + "<archive major_version=\"0\" minor_version=\"3\">\n"
        + $"<datetime>{CreationTime}</datetime>\n"
        + $"<id>{OriginalId}</id>\n"
        + "</archive>\n";

    // A multi-region control with no regions: every member resolves to no scene.
    static string MultiControl() =>
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n"
        + "<archive major_version=\"0\" minor_version=\"3\">\n"
        + "<row></row>\n"
        + "</archive>\n";

    static string Member(string sections) =>
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<RegionSettings>\n" + sections + "</RegionSettings>";

    static string General(string inner) => "  <General>\n" + inner + "  </General>\n";

    static string Ground(string inner) => "  <GroundTextures>\n" + inner + "  </GroundTextures>\n";

    static string Terrain(string inner) => "  <Terrain>\n" + inner + "  </Terrain>\n";

    static string Scalar(string name, string text) => $"    <{name}>{text}</{name}>\n";

    static RegionSettings DecoySettings()
    {
        var rs = new RegionSettings
        {
            RegionUUID = RegionId,
            AgentLimit = 91,
            Maturity = 3,
            ObjectBonus = 0.75,
            WaterHeight = 25,
            Elevation1SW = 11,
            Elevation2SW = 61,
            TerrainTexture1 = new UUID("00000000-0000-0000-0000-0000000000e1"),
            TerrainTexture2 = new UUID("00000000-0000-0000-0000-0000000000e2"),
            TerrainTexture3 = new UUID("00000000-0000-0000-0000-0000000000e3"),
            TerrainTexture4 = new UUID("00000000-0000-0000-0000-0000000000e4"),
            TerrainPBR1 = new UUID("00000000-0000-0000-0000-0000000000e5"),
            TerrainPBR2 = new UUID("00000000-0000-0000-0000-0000000000e6"),
            TerrainPBR3 = new UUID("00000000-0000-0000-0000-0000000000e7"),
            TerrainPBR4 = new UUID("00000000-0000-0000-0000-0000000000e8"),
            TelehubObject = new UUID("00000000-0000-0000-0000-0000000000d2"),
            Sandbox = true,
            GodBlockSearch = true,
            Casino = true,
            CovenantChangedDateTime = 1234567,
        };
        rs.AddSpawnPoint(new SpawnPoint { Yaw = 9, Pitch = 8, Distance = 7 });
        return rs;
    }

    static string EnvText(int version)
    {
        var environment = new ViewerEnvironment { version = version };
        return ViewerEnvironment.ToOSDString(environment);
    }

    static string Connection(string path) => "Data Source=" + Path.GetFullPath(path) + ";Version=3;";

    static object Observe(int index, CaseSpec spec)
    {
        // A unique directory per run: a crashed earlier run can leave its
        // scratch behind, and a reused PID would otherwise let this run
        // observe over those files and delete content it never created.
        string scratch = Directory.CreateTempSubdirectory(
            $"ferroan-oar-settings-{spec.Name}-{Environment.ProcessId}").FullName;
        string simPath = Path.Combine(scratch, "sim.sqlite");
        string estatePath = Path.Combine(scratch, "estate.sqlite");
        string oarPath = Path.Combine(scratch, "region.oar");
        SQLiteSimulationData seed = null;
        SQLiteSimulationData sim = null;
        SQLiteSimulationData readback = null;
        try
        {
            _ = new SceneManager();
            var helpers = new SceneHelpers();
            var config = new IniConfigSource();
            config.AddConfig("ClientStack.LindenCaps");
            config.Configs["ClientStack.LindenCaps"].Set("Cap_EnvironmentSettings", "localhost");
            var scene = helpers.SetupScene(spec.Name, RegionId, (uint)(1000 + index), 1000, config);

            var estate = new SQLiteEstateStore(Connection(estatePath));

            RegionSettings decoy = DecoySettings();
            string envSeed = spec.EnvVersion >= 0 ? EnvText(spec.EnvVersion) : null;
            // Seed the scratch file with a first store instance, then
            // initialise the observed instance over the seeded file. The
            // store reads settings rows and spawn points from its
            // Initialise-time dataset while spawn writes go straight to the
            // file, so seeding after Initialise would leave the readback
            // spawns empty — an artifact a real server, whose file already
            // holds its rows, never sees.
            {
                seed = new SQLiteSimulationData();
                seed.Initialise(Connection(simPath));
                seed.StoreRegionSettings(decoy);
                if (envSeed is not null)
                    seed.StoreRegionEnvironmentSettings(RegionId, envSeed);
            }
            sim = new SQLiteSimulationData();
            sim.Initialise(Connection(simPath));
            if (spec.Estate)
            {
                EstateSettings estateSeed = estate.LoadEstateSettings(RegionId, true);
                estateSeed.AllowDirectTeleport = false;
                estateSeed.AllowEnvironmentOverride = false;
                estateSeed.EstateName = "seeded estate";
                estate.StoreEstateSettings(estateSeed);
            }

            // The scene's simulation data service is the scratch store from
            // here on. The server wires the real service before its modules
            // load, and EnvironmentModule reads the seeded environment row
            // through the scene's service property in RegionLoaded, so the
            // swap must precede SetupSceneModules. The production connector
            // (SimulationDataService) is a pure delegate to the store, so the
            // adapter observes the same calls.
            InstallSimulationDataService(scene, new SimulationDataAdapter(sim));

            // The settings and estate wiring of Scene.Init, over the scratch
            // stores: LoadRegionSettings creates the row when absent and hooks
            // OnSave, and Init replaces zero textures with the shipped defaults.
            RegionSettings live = sim.LoadRegionSettings(RegionId);
            if (ApplyInitTextureDefaults(live))
                live.Save();
            scene.RegionInfo.RegionSettings = live;
            scene.RegionInfo.EstateSettings = estate.LoadEstateSettings(RegionId, false);
            scene.RegisterModuleInterface<IEstateDataService>(new EstateServiceAdapter(estate));

            // EnvironmentModule's RegionLoaded reads the seeded environment
            // row to seed its version counter, so the stores are wired first.
            var archiver = new ArchiverModule();
            var environment = new EnvironmentModule();
            SceneHelpers.SetupSceneModules(
                scene, config,
                new TerrainModule(), archiver, new EstateManagementModule(),
                new EventQueueGetModule(), environment);
            // The module's AddRegion does not register its interface; the walk
            // finds it through RequestModuleInterface.
            scene.RegisterModuleInterface<IEnvironmentModule>(environment);

            int[] handshakes = new int[2];
            for (int i = 0; i < 2; i++)
            {
                var agent = new AgentCircuitData
                {
                    AgentID = new UUID($"00000000-0000-0000-0000-0000000000a{i + 1}"),
                    firstname = "Viewer",
                    lastname = i == 0 ? "One" : "Two",
                    circuitcode = (uint)(7100 + i),
                    SessionID = new UUID($"00000000-0000-0000-0000-0000000000b{i + 1}"),
                    SecureSessionID = new UUID($"00000000-0000-0000-0000-0000000000c{i + 1}"),
                    CapsPath = "",
                };
                var client = new TestClient(agent, scene);
                int slot = i;
                client.OnRegionHandShakeReply += _ => handshakes[slot]++;
                AddClient(scene, client);
            }

            int? tarCut = WriteOar(oarPath, spec.Control, spec.Members, spec.TarCut);

            string threw = null;
            bool parseLogged;
            bool abortLogged;
            bool completedLogged;
            bool tailLogged;
            bool clearingLogged;
            bool telehubMissingLogged;
            var preSettings = scene.RegionInfo.RegionSettings;
            var preWalk = new
            {
                telehub = preSettings.TelehubObject.ToString(),
                spawns = preSettings.SpawnPoints().Count,
                agentLimit = preSettings.AgentLimit,
                sameLive = ReferenceEquals(preSettings, live),
            };
            using (var capture = new LogCapture())
            {
                try
                {
                    var command = new List<string> { "load", "oar", oarPath };
                    if (spec.Merge)
                        command.Add("--merge");
                    archiver.HandleLoadOarConsoleCommand("RegionArchiverModule", command.ToArray());
                }
                catch (Exception error)
                {
                    threw = error.GetType().Name + ": " + error.Message;
                }
                IReadOnlyList<string> messages = capture.Messages;
                parseLogged = messages.Any(m =>
                    m.Contains("Could not parse region settings file", StringComparison.Ordinal));
                abortLogged = messages.Any(m =>
                    m.Contains("Aborting load with error in archive file", StringComparison.Ordinal));
                completedLogged = messages.Any(m =>
                    m.Contains("Successfully loaded archive", StringComparison.Ordinal));
                tailLogged = messages.Any(m =>
                    m.Contains("[ARCHIVER]: Loading region ", StringComparison.Ordinal));
                clearingLogged = messages.Any(m =>
                    m.Contains("Clearing all existing scene objects", StringComparison.Ordinal));
                telehubMissingLogged = messages.Any(m =>
                    m.Contains("Telehub object not found", StringComparison.Ordinal));
            }

            readback = new SQLiteSimulationData();
            readback.Initialise(Connection(simPath));
            RegionSettings row = readback.LoadRegionSettings(RegionId);
            string envRow = sim.LoadRegionEnvironmentSettings(RegionId);
            RegionSettings memory = scene.RegionInfo.RegionSettings;
            EstateSettings memoryEstate = scene.RegionInfo.EstateSettings;

            return new
            {
                name = spec.Name,
                merge = spec.Merge,
                control = spec.Control,
                members = spec.Members.Select(m => new
                {
                    path = m.Path,
                    text = m.Text,
                    bytes = m.Bytes is null
                        ? null
                        : m.Bytes.Select(b => (int)b).ToArray(),
                }).ToArray(),
                tarCut,
                seed = new
                {
                    envVersion = spec.EnvVersion,
                    estate = spec.Estate,
                    settings = SettingsDump(decoy),
                    environment = envSeed,
                },
                post = new
                {
                    memory = SettingsDump(memory),
                    stored = SettingsDump(row),
                    memoryCacheIdChanged = memory.CacheID != decoy.CacheID && memory.CacheID != UUID.Zero,
                    storedCacheIdChanged = row.CacheID != decoy.CacheID && row.CacheID != UUID.Zero,
                    environmentRow = envRow.Length == 0 ? null : envRow,
                    regionEnvironmentVersion = (int?)scene.RegionEnvironment?.version,
                    estateRow = EstateDump(estate.LoadEstateSettings(RegionId, false)),
                    memoryEstate = new
                    {
                        allowDirectTeleport = memoryEstate.AllowDirectTeleport,
                        allowEnvironmentOverride = memoryEstate.AllowEnvironmentOverride,
                    },
                    handshakes,
                    preWalk,
                    memoryIsLive = ReferenceEquals(live, scene.RegionInfo.RegionSettings),
                    tailLogged,
                    clearingLogged,
                    telehubMissingLogged,
                    parseLogged,
                    abortLogged,
                    completedLogged,
                    threw,
                },
            };
        }
        finally
        {
            // Close the simulation-data handles before the delete: an open
            // handle would block the removal on Windows and leave the
            // directory behind. The estate store has no close path — the
            // pin keeps its connection for the process lifetime — so on
            // Windows its handle can still block the removal, and the
            // catch below lets the run leave the scratch behind instead
            // of failing.
            seed?.Dispose();
            sim?.Dispose();
            readback?.Dispose();
            try
            {
                Directory.Delete(scratch, true);
            }
            catch (IOException)
            {
                // A locked scratch file does not change the observation.
            }
        }
    }

    static bool ApplyInitTextureDefaults(RegionSettings rs)
    {
        bool updated = false;
        if (rs.TerrainTexture1.IsZero())
        {
            rs.TerrainTexture1 = RegionSettings.DEFAULT_TERRAIN_TEXTURE_1;
            updated = true;
        }
        if (rs.TerrainTexture2.IsZero())
        {
            rs.TerrainTexture2 = RegionSettings.DEFAULT_TERRAIN_TEXTURE_2;
            updated = true;
        }
        if (rs.TerrainTexture3.IsZero())
        {
            rs.TerrainTexture3 = RegionSettings.DEFAULT_TERRAIN_TEXTURE_3;
            updated = true;
        }
        if (rs.TerrainTexture4.IsZero())
        {
            rs.TerrainTexture4 = RegionSettings.DEFAULT_TERRAIN_TEXTURE_4;
            updated = true;
        }
        if (rs.TerrainPBR1.IsZero() && rs.TerrainPBR2.IsZero()
            && rs.TerrainPBR3.IsZero() && rs.TerrainPBR4.IsZero())
        {
            rs.TerrainPBR1 = rs.TerrainTexture1;
            rs.TerrainPBR2 = rs.TerrainTexture2;
            rs.TerrainPBR3 = rs.TerrainTexture3;
            rs.TerrainPBR4 = rs.TerrainTexture4;
            updated = true;
        }
        return updated;
    }

    static void AddClient(Scene scene, TestClient client)
    {
        FieldInfo field = typeof(SceneBase).GetField(
            "m_clientManager", BindingFlags.Instance | BindingFlags.NonPublic)
            ?? throw new InvalidOperationException("m_clientManager not found");
        var manager = (ClientManager)field.GetValue(scene)
            ?? throw new InvalidOperationException("the scene has no client manager");
        manager.Add(client);
    }

    static object SettingsDump(RegionSettings rs) => new
    {
        regionUuid = rs.RegionUUID.ToString(),
        agentLimit = rs.AgentLimit,
        allowDamage = rs.AllowDamage,
        allowLandJoinDivide = rs.AllowLandJoinDivide,
        allowLandResell = rs.AllowLandResell,
        blockFly = rs.BlockFly,
        blockLandShowInSearch = rs.BlockShowInSearch,
        blockTerraform = rs.BlockTerraform,
        disableCollisions = rs.DisableCollisions,
        disablePhysics = rs.DisablePhysics,
        disableScripts = rs.DisableScripts,
        maturity = rs.Maturity,
        restrictPushing = rs.RestrictPushing,
        objectBonus = rs.ObjectBonus,
        elevation1Sw = rs.Elevation1SW,
        elevation1Nw = rs.Elevation1NW,
        elevation1Se = rs.Elevation1SE,
        elevation1Ne = rs.Elevation1NE,
        elevation2Sw = rs.Elevation2SW,
        elevation2Nw = rs.Elevation2NW,
        elevation2Se = rs.Elevation2SE,
        elevation2Ne = rs.Elevation2NE,
        waterHeight = rs.WaterHeight,
        terrainRaiseLimit = rs.TerrainRaiseLimit,
        terrainLowerLimit = rs.TerrainLowerLimit,
        useEstateSun = rs.UseEstateSun,
        sandbox = rs.Sandbox,
        fixedSun = rs.FixedSun,
        sunPosition = rs.SunPosition,
        telehubObject = rs.TelehubObject.ToString(),
        terrainTexture1 = rs.TerrainTexture1.ToString(),
        terrainTexture2 = rs.TerrainTexture2.ToString(),
        terrainTexture3 = rs.TerrainTexture3.ToString(),
        terrainTexture4 = rs.TerrainTexture4.ToString(),
        terrainPbr1 = rs.TerrainPBR1.ToString(),
        terrainPbr2 = rs.TerrainPBR2.ToString(),
        terrainPbr3 = rs.TerrainPBR3.ToString(),
        terrainPbr4 = rs.TerrainPBR4.ToString(),
        covenant = rs.Covenant.ToString(),
        covenantChangedDateTime = rs.CovenantChangedDateTime,
        terrainImageId = rs.TerrainImageID.ToString(),
        parcelImageId = rs.ParcelImageID.ToString(),
        godBlockSearch = rs.GodBlockSearch,
        casino = rs.Casino,
        loadedCreationDateTime = rs.LoadedCreationDateTime,
        loadedCreationId = rs.LoadedCreationID,
        spawnPoints = rs.SpawnPoints()
            .Select(sp => new { yaw = sp.Yaw, pitch = sp.Pitch, distance = sp.Distance })
            .ToArray(),
    };

    static object EstateDump(EstateSettings es) => new
    {
        estateId = es.EstateID,
        name = es.EstateName,
        allowDirectTeleport = es.AllowDirectTeleport,
        allowEnvironmentOverride = es.AllowEnvironmentOverride,
    };

    /// Writes the case's archive and returns the tar truncation offset when
    /// the case is a `TarCut` one, null otherwise. The gzip is complete over
    /// whatever tar bytes are written, so the walk fails at the same place
    /// in the tar stream on both readers.
    static int? WriteOar(string path, string control, CaseMember[] members, bool tarCut)
    {
        using var tar = new MemoryStream();
        WriteTar(tar, "archive.xml", Encoding.ASCII.GetBytes(control));
        foreach (CaseMember member in members)
            WriteTar(tar, member.Path, member.Bytes ?? Encoding.UTF8.GetBytes(member.Text));
        int? cut = null;
        if (tarCut)
        {
            // The archive ends 100 bytes into the next member's header. The
            // walk reads every member above, then the header read comes up
            // short: BinaryReader hands back the 100 bytes it has, the
            // header's first byte is not a null, and the read of
            // `header[156]` throws, which the walk's catch logs as
            // "Aborting load". Ferroan fails on the same short block. The
            // truncated tar is what a cut-short writer leaves behind.
            byte[] header = new byte[100];
            Encoding.ASCII.GetBytes("assets/cut.bin").CopyTo(header, 0);
            tar.Write(header, 0, header.Length);
            cut = (int)tar.Length;
        }
        else
        {
            tar.Write(new byte[1024]);
        }
        using var file = File.Create(path);
        using var gzip = new GZipStream(file, CompressionLevel.SmallestSize);
        gzip.Write(tar.ToArray());
        return cut;
    }

    static void WriteTar(Stream tar, string name, byte[] body)
    {
        byte[] header = new byte[512];
        byte[] nameBytes = Encoding.ASCII.GetBytes(name);
        if (nameBytes.Length > 100)
            throw new InvalidOperationException(name);
        nameBytes.CopyTo(header, 0);
        PutOctal(header, 100, 8, Convert.ToInt32("644", 8));
        PutOctal(header, 108, 8, 0);
        PutOctal(header, 116, 8, 0);
        PutOctal(header, 124, 12, body.Length);
        PutOctal(header, 136, 12, 0);
        for (int i = 148; i < 156; i++)
            header[i] = 0x20;
        header[156] = (byte)'0';
        Encoding.ASCII.GetBytes("ustar").CopyTo(header, 257);
        header[262] = 0;
        header[263] = (byte)'0';
        header[264] = (byte)'0';
        int sum = 0;
        foreach (byte b in header)
            sum += b;
        PutOctal(header, 148, 7, sum);
        header[155] = 0x20;
        tar.Write(header);
        tar.Write(body);
        int pad = (512 - (body.Length % 512)) % 512;
        if (pad != 0)
            tar.Write(new byte[pad]);
    }

    static void PutOctal(byte[] header, int offset, int width, int value)
    {
        string text = Convert.ToString(value, 8).PadLeft(width - 1, '0');
        Encoding.ASCII.GetBytes(text).CopyTo(header, offset);
        header[offset + width - 1] = 0;
    }

    /// The scene's simulation data service over the scratch store. The walk's
    /// environment module reaches it through `Scene.SimulationDataService`;
    /// the in-memory service the test scene was constructed with would keep
    /// every environment write off the store under observation.
    sealed class SimulationDataAdapter(ISimulationDataStore database) : ISimulationDataService
    {
        public void StoreObject(SceneObjectGroup obj, UUID regionUUID) =>
            database.StoreObject(obj, regionUUID);

        public void RemoveObject(UUID uuid, UUID regionUUID) =>
            database.RemoveObject(uuid, regionUUID);

        public void StorePrimInventory(UUID primID, ICollection<TaskInventoryItem> items) =>
            database.StorePrimInventory(primID, items);

        public List<SceneObjectGroup> LoadObjects(UUID regionUUID) =>
            database.LoadObjects(regionUUID);

        public void StoreTerrain(TerrainData terrain, UUID regionID) =>
            database.StoreTerrain(terrain, regionID);

        public void StoreBakedTerrain(TerrainData terrain, UUID regionID) =>
            database.StoreBakedTerrain(terrain, regionID);

        public void StoreTerrain(double[,] terrain, UUID regionID) =>
            database.StoreTerrain(terrain, regionID);

        public double[,] LoadTerrain(UUID regionID) => database.LoadTerrain(regionID);

        public TerrainData LoadTerrain(UUID regionID, int pSizeX, int pSizeY, int pSizeZ) =>
            database.LoadTerrain(regionID, pSizeX, pSizeY, pSizeZ);

        public TerrainData LoadBakedTerrain(UUID regionID, int pSizeX, int pSizeY, int pSizeZ) =>
            database.LoadBakedTerrain(regionID, pSizeX, pSizeY, pSizeZ);

        public void StoreLandObject(ILandObject parcel) => database.StoreLandObject(parcel);

        public void RemoveLandObject(UUID globalID) => database.RemoveLandObject(globalID);

        public List<LandData> LoadLandObjects(UUID regionUUID) =>
            database.LoadLandObjects(regionUUID);

        public void StoreRegionSettings(RegionSettings rs) => database.StoreRegionSettings(rs);

        public RegionSettings LoadRegionSettings(UUID regionUUID) =>
            database.LoadRegionSettings(regionUUID);

        public string LoadRegionEnvironmentSettings(UUID regionUUID) =>
            database.LoadRegionEnvironmentSettings(regionUUID);

        public void StoreRegionEnvironmentSettings(UUID regionUUID, string settings) =>
            database.StoreRegionEnvironmentSettings(regionUUID, settings);

        public void RemoveRegionEnvironmentSettings(UUID regionUUID) =>
            database.RemoveRegionEnvironmentSettings(regionUUID);

        public UUID[] GetObjectIDs(UUID regionID) => database.GetObjectIDs(regionID);

        public void SaveExtra(UUID regionID, string name, string value) =>
            database.SaveExtra(regionID, name, value);

        public void RemoveExtra(UUID regionID, string name) =>
            database.RemoveExtra(regionID, name);

        public Dictionary<string, string> GetExtra(UUID regionID) => database.GetExtra(regionID);
    }

    /// Points the scene's protected service field at the adapter. The field
    /// starts as the in-memory test service the scene was constructed with.
    static void InstallSimulationDataService(Scene scene, ISimulationDataService service)
    {
        FieldInfo field = typeof(Scene).GetField(
            "m_SimulationDataService", BindingFlags.Instance | BindingFlags.NonPublic)
            ?? throw new InvalidOperationException("m_SimulationDataService not found");
        field.SetValue(scene, service);
    }

    /// The estate service the walk reaches through `EstateDataServiceSafe`.
    /// The connector delegates `StoreEstateSettings` straight to the store, so
    /// this delegation writes the same rows.
    sealed class EstateServiceAdapter(SQLiteEstateStore store) : IEstateDataService
    {
        public EstateSettings LoadEstateSettings(UUID regionID, bool create) =>
            store.LoadEstateSettings(regionID, create);

        public EstateSettings LoadEstateSettings(int estateID) => store.LoadEstateSettings(estateID);

        public EstateSettings CreateNewEstate(int estateID = 0) => store.CreateNewEstate(estateID);

        public List<EstateSettings> LoadEstateSettingsAll() => store.LoadEstateSettingsAll();

        public void StoreEstateSettings(EstateSettings es) => store.StoreEstateSettings(es);

        public List<int> GetEstates(string search) => store.GetEstates(search);

        public List<int> GetEstatesByOwner(UUID ownerID) => store.GetEstatesByOwner(ownerID);

        public List<int> GetEstatesAll() => store.GetEstatesAll();

        public bool LinkRegion(UUID regionID, int estateID) => store.LinkRegion(regionID, estateID);

        public List<UUID> GetRegions(int estateID) => store.GetRegions(estateID);

        public bool DeleteEstate(int estateID) => store.DeleteEstate(estateID);
    }
}