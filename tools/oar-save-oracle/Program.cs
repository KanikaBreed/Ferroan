// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// The Q676 observation: what Pin10 `save oar` writes, and what it calls the
// members it writes. Q677 adds one group to it, Q679 the `assets` group and
// Q680 the `region_assets` group — the terrain-texture, PBR, environment and
// parcel-media block `ArchiveOneRegion` runs beside the object walk
// (`ArchiveWriteRequest.cs` 299–338).
//
// The `saves` group calls ArchiverModule.HandleSaveOarConsoleCommand on an
// in-process scene and reads the archive back with the pinned TarArchiveReader,
// so the member paths and their order are the writer's own and not a
// re-derivation of them. The `grammar` group runs the console forms the seven
// recorded lines never use —
// the `--` pieces, the `+` and `-` suffixes, the bundles and inline values of
// the two short options that take a value, and the unregistered forms —
// through the handler's own `NDesk.Options` registrations copied verbatim and
// through the handler itself, and records what each of the two runs answered.
// The `controls` group calls ArchiveWriteRequest.CreateControlFile over scenes
// the program places on the grid, with the `datetime` element replaced by a
// fixed stamp. The `names` group calls the pinned ArchiveConstants naming
// functions over fixed ids, names and positions. The `serialise` group (Q677)
// calls the pinned SerialiserModule.SerializeGroupToXml2 over the placed prim
// under the option dictionaries `--publish` and `-home` fill, which is the call
// ArchiveWriteRequest.Save makes at 624.
//
// A member's body is not recorded, with the one exception of the `serialise`
// group's documents, which are the object writer's own output and not an archive
// member: the archive bodies belong to the rows that write them (P5.66 writes
// `settings/` and `landdata/`, P5.64 `objects/` and `terrains/`, P5.65
// `assets/`), and a size in the `saves` group would go red on a change those
// rows own. What the `saves` group records is the layout: which members exist,
// in what order, with which type flag, and the control file's own text.
//
// The compressed bytes are not recorded either. Ferroan writes the same tar
// stream through flate2, whose deflate output is not .NET GZipStream's, so a
// gzip comparison would fail on a correct port; the tar stream inside is what
// the fixture pins, byte for byte, through fixtures/oar-control.

using System.Diagnostics;
using System.Globalization;
using System.Reflection;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.RegularExpressions;
using Nini.Config;
using OpenMetaverse;
using OpenMetaverse.StructuredData;
using OpenSim.Framework;
using OpenSim.Framework.Serialization;
using OpenSim.Region.CoreModules.Framework.UserManagement;
using OpenSim.Region.CoreModules.World.Archiver;
using OpenSim.Region.CoreModules.World.Land;
using OpenSim.Region.CoreModules.World.Permissions;
using OpenSim.Region.CoreModules.World.Serialiser;
using OpenSim.Region.CoreModules.World.Terrain;
using OpenSim.Region.CoreModules.World.Terrain.FileLoaders;
using OpenSim.Region.Framework.Interfaces;
using OpenSim.Region.Framework.Scenes;
using OpenSim.Tests.Common;
using OpenSim.Services.Interfaces;
using RegionInfo = OpenSim.Framework.RegionInfo;

namespace Ferroan.OarSaveOracle;

static class Program
{
    const string Fixture = "save.json";
    const string Stamp = "1700000000";

    static readonly UUID SceneId = new("11111111-2222-3333-4444-555555555555");
    static readonly UUID WestId = new("11111111-1111-1111-1111-111111111111");
    static readonly UUID EastId = new("22222222-2222-2222-2222-222222222222");
    static readonly UUID NorthId = new("33333333-3333-3333-3333-333333333333");
    static readonly UUID PrimOwner = new("eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee");
    static readonly UUID ObjectA = new("bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb");
    static readonly UUID ObjectB = new("cccccccc-cccc-4ccc-8ccc-cccccccccccc");
    static readonly UUID ParcelA = new("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa");
    static readonly UUID ParcelB = new("dddddddd-dddd-4ddd-8ddd-dddddddddddd");

    /// <summary>
    /// The files the recorded values came from: the eight the layout, the
    /// console observations and the object writer's two options call, the three
    /// Q679 adds for the gatherer and the two asset writers, <c>DAMap.cs</c>
    /// from the review round of 16 December, and the seven Q680 adds — the four
    /// environment classes the region block's gather walks
    /// (<c>ViewerEnvironment.cs</c>, <c>ViewerDaycycle.cs</c>,
    /// <c>ViewerSky.cs</c> and <c>ViewerWater.cs</c>, the daycycle's
    /// <c>GatherAssets</c> at 377–388 fixing the water frames before the sky
    /// frames order this row records),
    /// <c>RegionSettings.cs</c> whose eight terrain ids and the eight defaults
    /// they compare against the block reads, <c>Util.cs</c> whose
    /// <c>AddToGatheredIds</c> is the write every environment id goes through,
    /// and <c>LandData.cs</c> whose <c>Environment</c> and <c>MediaID</c> the
    /// parcel loop reads.
    /// </summary>
    static readonly string[] Sources =
    {
        "Source/OpenSim.Region.CoreModules/World/Archiver/ArchiverModule.cs",
        "Source/OpenSim.Region.CoreModules/World/Archiver/ArchiveWriteRequest.cs",
        "Source/OpenSim.Region.CoreModules/World/Archiver/ArchiveScenesGroup.cs",
        "Source/OpenSim.Framework.Serialization/ArchiveConstants.cs",
        "Source/OpenSim.Framework.Serialization/TarArchiveReader.cs",
        "Source/OpenSim.Region.Framework/Scenes/Serialization/SceneObjectSerializer.cs",
        "Source/OpenSim.Framework.Serialization/External/ExternalRepresentationUtils.cs",
        "Source/OpenSim.Region.CoreModules/Framework/UserManagement/UserManagementModule.cs",
        "Source/OpenSim.Region.Framework/Scenes/UuidGatherer.cs",
        "Source/OpenSim.Region.CoreModules/World/Archiver/AssetsArchiver.cs",
        "Source/OpenSim.Region.CoreModules/World/Archiver/AssetsRequest.cs",
        "Source/OpenSim.Framework/DAMap.cs",
        "Source/OpenSim.Framework/ViewerEnvironment.cs",
        "Source/OpenSim.Framework/ViewerDaycycle.cs",
        "Source/OpenSim.Framework/ViewerSky.cs",
        "Source/OpenSim.Framework/ViewerWater.cs",
        "Source/OpenSim.Framework/RegionSettings.cs",
        "Source/OpenSim.Framework/Util.cs",
        "Source/OpenSim.Framework/LandData.cs",
    };

    static int Main(string[] args)
    {
        var enUs = CultureInfo.GetCultureInfo("en-US");
        CultureInfo.CurrentCulture = enUs;
        CultureInfo.CurrentUICulture = enUs;
        CultureInfo.DefaultThreadCurrentCulture = enUs;
        CultureInfo.DefaultThreadCurrentUICulture = enUs;

        if (args.Length == 4 && args[0] == "load-terrain" && args[2] == "--revision"
            && args[3].Length == 40 && args[3].All(Uri.IsHexDigit))
        {
            // The D180 evidence run: the gated Rust test hands this the archive
            // Ferroan wrote and reads the pin's load of its terrain member back.
            return LoadTerrain(args[1], args[3]);
        }

        if (args.Length != 4 || args[0] is not ("generate" or "verify") || args[2] != "--revision"
            || args[3].Length != 40 || !args[3].All(Uri.IsHexDigit))
        {
            Console.Error.WriteLine(
                "usage: OarSaveOracle generate|verify <directory> --revision <40 hex>");
            Console.Error.WriteLine(
                "       OarSaveOracle load-terrain <archive.oar> --revision <40 hex>");
            return 2;
        }

        // The fixture is labelled with the revision it was recorded at and built
        // from the sources the reference root names, so the two are bound here
        // rather than trusted: the argument has to be the pin
        // docs/REFERENCES.md records, and that pin has to be the HEAD of the
        // checkout the assembly was compiled against. tools/skywater-oracle
        // carries the same three-way check.
        string mismatch = ReferenceMismatch(args[3]);
        if (mismatch != null)
        {
            Console.Error.WriteLine("oar-save: " + mismatch);
            return 2;
        }

        // SceneHelpers loads service plugins by a relative filename, and the
        // console writes region.oar into the working directory.
        Directory.SetCurrentDirectory(AppContext.BaseDirectory);
        string scratch = Path.Combine(
            Path.GetTempPath(), "ferroan-oar-save-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(scratch);

        ArchiverModule archiver;
        Scene scene;
        string terrain;
        string serialiser;
        // Declared ahead of the try so the `perms` group below can initialise
        // `DefaultPermissionsModule` with the same config the scene was set up
        // with; nothing here throws before the scene exists.
        var config = new IniConfigSource();
        config.AddConfig("Modules");
        config.Configs["Modules"].Set("UserManagementModule", "BasicUserManagementModule");
        try
        {
            var helpers = new SceneHelpers();
            scene = helpers.SetupScene("SaveOar", SceneId, 1000, 1000, config);
            archiver = new ArchiverModule();
            var users = new UserManagementModule();
            SceneHelpers.SetupSceneModules(scene, config, archiver, users);
            scene.SetModuleInterfaces();
            if (scene.UserManagementModule == null)
            {
                Console.Error.WriteLine("oar-save: UserManagementModule was not registered");
                return 3;
            }

            // `Save` asks the scene for an ITerrainModule before it writes the
            // terrain member, and for an IRegionSerialiserModule before each
            // object, so without either the save stops where the module is
            // missing and never reaches the members after it. Each is
            // registered on its own: a failure of its own is recorded rather
            // than allowed to take the archiver, the parcels and the other
            // module with it.
            terrain = RegisterModule(scene, config, new TerrainModule());
            if (scene.RequestModuleInterface<ITerrainModule>() == null)
                terrain += " but no ITerrainModule is on the scene";
            serialiser = RegisterModule(scene, config, new SerialiserModule());
            if (scene.RequestModuleInterface<IRegionSerialiserModule>() == null)
                serialiser += " but no IRegionSerialiserModule is on the scene";

            // TestLandChannel's default parcel takes its GlobalID from
            // LandObject's constructor, which draws one at random, so the
            // recording would differ between two runs. The parcels are the
            // fixture's own data, like the region ids below, and two of them
            // exercise the per-parcel loop and its order.
            var parcels = scene.LandChannel.AllParcels();
            parcels.Clear();
            foreach (UUID parcel in new[] { ParcelA, ParcelB })
            {
                var land = new LandObject(UUID.Zero, false, scene);
                land.LandData.GlobalID = parcel;
                parcels.Add(land);
            }
        }
        catch (Exception error)
        {
            Console.Error.WriteLine("oar-save: the in-process scene could not be set up: "
                + error.GetType().FullName + ": " + error.Message);
            return 3;
        }

        var saves = new List<Dictionary<string, object>>
        {
            RunSave("default", scratch, archiver, new[] { "save", "oar" }),
            RunSave("noassets", scratch, archiver, new[] { "save", "oar", "--noassets" }),
            RunSave("explicit-path", scratch, archiver, new[] { "save", "oar", "isle.oar", "--noassets" }),
            RunSave("profile-warns", scratch, archiver,
                new[] { "save", "oar", "-profile", "isle", "--noassets" }),
            RunSave("publish-and-perm", scratch, archiver,
                new[] { "save", "oar", "--noassets", "--publish", "--perm=full" }),
            RunSave("all", scratch, archiver, new[] { "save", "oar", "--all", "--noassets" }),
        };
        Progress("saves");

        // The grammar the seven recorded lines never use. Each line runs twice,
        // over the same empty scene the first six saves ran over and before the
        // prim goes in: once through the handler's own `NDesk.Options`
        // registrations copied verbatim, so the parse's answer is recorded, and
        // once through `HandleSaveOarConsoleCommand` itself, so what the command
        // wrote is recorded. The two runs must agree on every line; a
        // disagreement means the copy has drifted from the handler and the
        // recording is refused rather than committed.
        var grammar = new List<Dictionary<string, object>>
        {
            Grammar("dash-dash-close", scratch, archiver,
                new[] { "save", "oar", "--", "--noassets" }),
            Grammar("dash-dash-path", scratch, archiver,
                new[] { "save", "oar", "--", "--", "region.oar" }),
            Grammar("dash-dash-pending-value", scratch, archiver,
                new[] { "save", "oar", "--home", "--", "x.oar" }),
            Grammar("all-plus", scratch, archiver,
                new[] { "save", "oar", "--all+", "region.oar" }),
            Grammar("all-minus", scratch, archiver,
                new[] { "save", "oar", "--all-", "region.oar" }),
            // Q677's review FIX: `publish` is registered the same way `all` is, so
            // the `-` suffix leaves the same shape — the key present with `false`
            // rather than the key absent — and the serializer's eleven reads of
            // that key are all `ContainsKey`, which is true here. The case records
            // the dictionary the pin's own parse leaves, which is what tells that
            // reading apart from a test of the value.
            Grammar("publish-minus", scratch, archiver,
                new[] { "save", "oar", "--publish-", "region.oar" }),
            Grammar("noassets-plus", scratch, archiver,
                new[] { "save", "oar", "--noassets+" }),
            Grammar("home-plus", scratch, archiver,
                new[] { "save", "oar", "--home+" }),
            Grammar("home-minus", scratch, archiver,
                new[] { "save", "oar", "--home-", "region.oar" }),
            Grammar("home-empty", scratch, archiver,
                new[] { "save", "oar", "--home=" }),
            Grammar("bundle-short-value", scratch, archiver,
                new[] { "save", "oar", "-ph", "x" }),
            Grammar("inline-short-value", scratch, archiver,
                new[] { "save", "oar", "-pisle" }),
            Grammar("short-separate-value", scratch, archiver,
                new[] { "save", "oar", "-p", "isle" }),
            Grammar("short-equals", scratch, archiver,
                new[] { "save", "oar", "-h=isle" }),
            Grammar("home-colon", scratch, archiver,
                new[] { "save", "oar", "--home:Isle" }),
            Grammar("unknown-long", scratch, archiver,
                new[] { "save", "oar", "--wat" }),
            Grammar("unknown-short", scratch, archiver,
                new[] { "save", "oar", "-q" }),
            Grammar("unknown-plus", scratch, archiver,
                new[] { "save", "oar", "--wat+" }),
            Grammar("pending-short", scratch, archiver,
                new[] { "save", "oar", "-p" }),
        };
        foreach (Dictionary<string, object> record in grammar)
        {
            string drift = GrammarDrift(record);
            if (drift != null)
            {
                Console.Error.WriteLine("oar-save: " + drift);
                return 2;
            }
        }
        Progress("grammar");

        // The prim goes in after those six, so the asset-heavy `default` case
        // runs over an empty scene and the object member is recorded on its own
        // with --noassets. The pin's own test helper builds it: one part named
        // "<prefix>Part1" at the region origin with a fixed id.
        var prim = PlacePrim(scene);
        Progress("prim " + ((bool)prim["added"] ? "added" : "failed"));
        saves.Add(RunSave("with-prim", scratch, archiver, new[] { "save", "oar", "--noassets" }));

        // Q677: the group the pinned serializer writes under the two options
        // `--publish` and `-home` set is the one `ArchiveOneRegion` reaches,
        // taken from the scene's own entities, and the module is the one the
        // scene holds, which is the one `SOPToXml2` resolves through
        // `sop.ParentGroup.Scene`. The group is picked here, while BoxPart1 is
        // the only one in the scene, because `GetEntities()` answers a
        // dictionary whose order is not specified. The call itself runs after
        // the P5.64 groups below, and the reason is recorded beside it.
        SceneObjectGroup serialised = null;
        foreach (var entity in scene.GetEntities())
        {
            if (entity is SceneObjectGroup candidate)
            {
                serialised = candidate;
                break;
            }
        }

        var controls = new List<Dictionary<string, object>>
        {
            Control("single", false, true, new[] { Placed(WestId, "Home", 4, 5, 256) }),
            Control("single-noassets", false, false, new[] { Placed(WestId, "Home", 4, 5, 256) }),
            Control("multi", true, true, new[]
            {
                Placed(WestId, "West", 10, 20, 256),
                Placed(EastId, "East Isle", 12, 20, 512),
                Placed(NorthId, "North", 10, 22, 256),
            }),
            Control("multi-one", true, true, new[] { Placed(WestId, "West", 10, 20, 256) }),
            Control("multi-empty", true, true, Array.Empty<Scene>()),
            Control("multi-varregion", true, true, new[]
            {
                Placed(WestId, "Small", 0, 0, 512),
                Placed(EastId, "Wide", 1, 0, 1024),
            }),
        };

        Progress("controls");

        // P5.64 (Q678): the two member bodies this row writes, the object
        // filter, the estate-owner permission gate and the TB198 terrain. Each
        // group runs on the scene the steps above left it, in this order, and
        // each records what the pinned writer then wrote.
        Progress("bodies");
        var bodies = BodyCase(scratch, archiver, scene);
        Progress("filters");
        var filters = FilterCase(scratch, archiver, scene);
        Progress("perms");
        var perms = PermCases(scratch, archiver, scene, config);
        Progress("tall");
        var tall = TallCase(scratch, archiver, scene);

        // Q677: the serialise group runs after every group that records the
        // placed part's text, `BodyCase` being one of the two that write it.
        // `Serialise` gives the part the group id, local id and creation date
        // this row's comparison needs; the P5.64 groups above record what the pin
        // wrote from the part as `PlacePrim` left it, so `bodies` pins the object
        // member's text with the zero group id the helper gives and `perms`
        // snapshots every entity's group id. A serialise that ran first put
        // `PartGroup` into both recordings, which is what the merged order did
        // until `verify` answered "fixture differs from the pinned observation".
        // The group it serialises was picked above, while BoxPart1 was the only
        // one in the scene.
        var serialise = Serialise(serialised, scene.UserManagementModule);
        Progress(
            "serialise "
                + ((List<Dictionary<string, object>>)serialise["cases"]).Count
                + " cases, seed "
                + (serialise["setup_error"] == null ? "loaded" : "failed"));

        // Q679 (P5.65): last but one, because it adds a second part to the
        // scene, deletes every group the rows above recorded and replaces the
        // asset service the scene caches — and the groups above walk
        // `GetEntities()`.
        var assetCases = AssetCases(scratch, archiver, scene);

        // Q680 (P5.65a): last, because it changes the region settings, the
        // region environment and a parcel's land data — every group above
        // recorded the scene as P5.63 through P5.65 left it, and this group's
        // own `region-defaults` case records the scene as Q679 left it before
        // the change.
        var regionAssetCases = RegionAssetCases(scratch, archiver, scene);

        var fixture = new Dictionary<string, object>
        {
            ["pin"] = args[3],
            ["stamp"] = Stamp,
            ["sources"] = Sources,
            ["scene"] = new Dictionary<string, object>
            {
                ["id"] = SceneId.ToString(),
                ["name"] = "SaveOar",
                ["loc_x"] = 1000,
                ["loc_y"] = 1000,
                ["size_x"] = (int)scene.RegionInfo.RegionSizeX,
                ["size_y"] = (int)scene.RegionInfo.RegionSizeY,
            },
            ["prim"] = prim,
            ["serialise"] = serialise,
            ["terrain_module"] = terrain,
            ["serialiser_module"] = serialiser,
            ["parcels"] = new[] { ParcelA.ToString(), ParcelB.ToString() },
            ["saves"] = saves,
            ["grammar"] = grammar,
            ["controls"] = controls,
            ["names"] = NameCases(),
            ["bodies"] = bodies,
            ["filters"] = filters,
            ["perms"] = perms,
            ["tall"] = tall,
            ["assets"] = assetCases,
            ["region_assets"] = regionAssetCases,
        };

        string json = JsonSerializer.Serialize(fixture, new JsonSerializerOptions { WriteIndented = true })
            .ReplaceLineEndings("\n") + "\n";
        string path = Path.GetFullPath(Path.Combine(args[1], Fixture));
        if (args[0] == "generate")
        {
            Directory.CreateDirectory(Path.GetDirectoryName(path)!);
            File.WriteAllText(path, json);
        }
        else
        {
            if (!File.Exists(path))
            {
                Console.Error.WriteLine($"oar-save: missing fixture {path}");
                return 1;
            }
            if (File.ReadAllText(path).ReplaceLineEndings("\n") != json)
            {
                Console.Error.WriteLine("oar-save: fixture differs from the pinned observation");
                return 1;
            }
        }
        try
        {
            Directory.Delete(scratch, true);
        }
        catch (IOException)
        {
            // The scratch directory is under the temp directory and holds no
            // evidence; leaving it behind is not worth failing the run over.
        }

        Console.WriteLine(
            $"oar-save: {saves.Count} saves, {grammar.Count} grammar lines, "
            + $"{controls.Count} control files, "
            + $"{((List<Dictionary<string, object>>)fixture["names"]).Count} names, "
            + "bodies, filters, perms, tall, serialise, assets and region assets recorded, "
            + $"{args[0]} passed");
        return 0;
    }

    // ------------------------------------------------------- revision binding

    /// <summary>
    /// Why the revision the caller named is not the one this observation was
    /// built from, or <see langword="null"/> when it is. The root is the one
    /// baked into this assembly at build time, so a <c>--revision</c> that
    /// disagrees with it, with the pin <c>docs/REFERENCES.md</c> records, or
    /// with that checkout's own <c>HEAD</c> cannot label the fixture.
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

    // ------------------------------------------------------------------ saves

    /// <summary>
    /// A line on the standard error, which <c>RunSave</c> does not redirect, so
    /// a run that stops can be seen to have stopped between two cases.
    /// </summary>
    static void Progress(string stage)
    {
        Console.Error.WriteLine("oar-save: " + stage);
    }

    /// <summary>
    /// One <c>HandleSaveOarConsoleCommand</c> line, and the members the archive
    /// it wrote holds.
    /// </summary>
    static Dictionary<string, object> RunSave(string name, string scratch, ArchiverModule archiver, string[] args)
    {
        // One directory per case, so a case that writes nothing cannot be
        // answered by the previous case's archive. The path the console resolved
        // is the file that appeared rather than a guess at argv[2]: `-profile`
        // takes a value, so `-profile isle` leaves `isle` out of the positional
        // list and the default name is the one written.
        string dir = Path.Combine(scratch, name);
        Directory.CreateDirectory(dir);
        var members = new List<Dictionary<string, object>>();
        string thrown = null;
        string console;
        var captured = new StringWriter();
        TextWriter previous = Console.Out;
        Directory.SetCurrentDirectory(dir);
        Progress("save " + name);
        try
        {
            Console.SetOut(captured);
            archiver.HandleSaveOarConsoleCommand("save oar", args);
        }
        catch (Exception error)
        {
            thrown = error.GetType().FullName + ": " + error.Message;
        }
        finally
        {
            Console.SetOut(previous);
            Directory.SetCurrentDirectory(AppContext.BaseDirectory);
        }
        console = captured.ToString();
        Progress("save " + name + " returned");

        string[] writtenFiles = Directory.GetFiles(dir, "*.oar");
        string file = writtenFiles.Length == 1 ? Path.GetFileName(writtenFiles[0]) : null;
        bool exists = file != null;
        if (exists)
        {
            using var gzip = new System.IO.Compression.GZipStream(
                File.OpenRead(Path.Combine(dir, file)),
                System.IO.Compression.CompressionMode.Decompress);
            var reader = new TarArchiveReader(gzip);
            while (true)
            {
                byte[] body;
                string path;
                TarArchiveReader.TarEntryType kind;
                try
                {
                    body = reader.ReadEntry(out path, out kind);
                }
                catch (Exception)
                {
                    // A header the reader cannot finish. That is what a
                    // truncated archive looks like from the other side, and it
                    // ends the list.
                    break;
                }
                if (body == null)
                {
                    // `ReadEntry` answers null at the end of the archive rather
                    // than throwing, and it answers it for every later call as
                    // well, so a loop that waits for an exception spins here.
                    break;
                }
                var member = new Dictionary<string, object>
                {
                    ["path"] = path,
                    ["kind"] = kind.ToString(),
                };
                if (path == ArchiveConstants.CONTROL_FILE_PATH)
                {
                    member["control"] = body == null ? null : StampTime(Encoding.UTF8.GetString(body));
                }
                // Q679: the `assets/` bodies this row owns. The compressed bytes
                // are not recorded — flate2's deflate output is not .NET
                // GZipStream's — so an asset member carries its declared size and
                // the digest of its own bytes, which is what tells two archives
                // holding the same name apart.
                if (path.StartsWith(ArchiveConstants.ASSETS_PATH, StringComparison.Ordinal) && body != null)
                {
                    member["size"] = body.Length;
                    member["digest"] = Digest(body);
                }
                members.Add(member);
            }
            reader.Close();
        }

        return new Dictionary<string, object>
        {
            ["name"] = name,
            ["args"] = args,
            ["thrown"] = thrown,
            ["console"] = console,
            ["written"] = file,
            ["exists"] = exists,
            ["members"] = members,
        };
    }

    // --------------------------------------------------------------- grammar

    /// <summary>
    /// One grammar line, run twice. The first run parses it with the
    /// <c>NDesk.Options</c> registrations <c>HandleSaveOarConsoleCommand</c>
    /// makes, copied verbatim from <c>ArchiverModule.cs</c> 280–288 into the
    /// method below, so what the pinned parse answers — the positional list, the
    /// dictionary the delegates fill, the console text and any exception — is
    /// recorded rather than derived. The second run is the handler itself, in a
    /// directory of its own, so what the command wrote is recorded. The file the
    /// command writes need not end in <c>.oar</c>: a grammar line can resolve the
    /// path to <c>--noassets</c> or <c>-q</c>, so the single file in the
    /// directory is the archive, whatever it is named.
    /// </summary>
    static Dictionary<string, object> Grammar(string name, string scratch, ArchiverModule archiver, string[] args)
    {
        Progress("grammar " + name);
        var options = new Dictionary<string, object>();
        var ops = new NDesk.Options.OptionSet();
        // The registrations below are ArchiverModule.cs 280–288 verbatim; a
        // drift from the handler is what `GrammarDrift` refuses the recording over.
        // legacy argument [obsolete]
        ops.Add("p|profile=", delegate(string v) { Console.WriteLine("\n WARNING: -profile option is obsolete and it will not work. Use -home instead.\n"); });
        // preferred
        ops.Add("h|home=", delegate(string v) { options["home"] = v; });

        ops.Add("noassets", delegate(string v) { options["noassets"] = v != null; });
        ops.Add("publish", v => options["wipe-owners"] = v != null);
        ops.Add("perm=", delegate(string v) { options["checkPermissions"] = v; });
        ops.Add("all", delegate(string v) { options["all"] = v != null; });

        var captured = new StringWriter();
        TextWriter previous = Console.Out;
        List<string> mainParams = null;
        string thrown = null;
        try
        {
            Console.SetOut(captured);
            mainParams = new List<string>(ops.Parse(args));
        }
        catch (Exception error)
        {
            thrown = error.GetType().FullName + ": " + error.Message;
        }
        finally
        {
            Console.SetOut(previous);
        }
        string parseConsole = captured.ToString();

        string dir = Path.Combine(scratch, name);
        Directory.CreateDirectory(dir);
        var capturedCommand = new StringWriter();
        TextWriter previousCommand = Console.Out;
        string commandThrown = null;
        Directory.SetCurrentDirectory(dir);
        try
        {
            Console.SetOut(capturedCommand);
            archiver.HandleSaveOarConsoleCommand("save oar", args);
        }
        catch (Exception error)
        {
            commandThrown = error.GetType().FullName + ": " + error.Message;
        }
        finally
        {
            Console.SetOut(previousCommand);
            Directory.SetCurrentDirectory(AppContext.BaseDirectory);
        }
        string commandConsole = capturedCommand.ToString();
        string[] files = Directory.GetFiles(dir);
        string written = files.Length == 1 ? Path.GetFileName(files[0]) : null;
        bool exists = written != null;

        return new Dictionary<string, object>
        {
            ["name"] = name,
            ["args"] = args,
            ["parse"] = new Dictionary<string, object>
            {
                ["thrown"] = thrown,
                ["main_params"] = mainParams,
                ["console"] = parseConsole,
                ["options"] = options,
            },
            ["command"] = new Dictionary<string, object>
            {
                ["thrown"] = commandThrown,
                ["console"] = commandConsole,
                ["written"] = written,
                ["exists"] = exists,
            },
        };
    }

    /// <summary>
    /// Why one grammar case's two runs disagree, or <see langword="null"/> when
    /// they agree. The parse half stands in for the handler only while the two
    /// answer the same line the same way: the same exception, the same console
    /// text, and — when neither threw — the file the handler wrote at the path
    /// the positional list resolves to. `region.oar` is
    /// `DEFAULT_OAR_BACKUP_FILENAME` (ArchiverModule.cs 54), which is protected,
    /// so it is named here as the handler names it.
    /// </summary>
    static string GrammarDrift(Dictionary<string, object> record)
    {
        string name = (string)record["name"];
        var parse = (Dictionary<string, object>)record["parse"];
        var command = (Dictionary<string, object>)record["command"];
        string parseThrown = (string)parse["thrown"];
        string commandThrown = (string)command["thrown"];
        if (parseThrown == null && commandThrown == null)
        {
            var mainParams = (List<string>)parse["main_params"];
            string derived = mainParams.Count > 2 ? mainParams[2] : "region.oar";
            if (!(bool)command["exists"])
                return $"{name}: the parse resolved {derived} but the command wrote nothing";
            string written = (string)command["written"];
            if (written != derived)
                return $"{name}: the parse resolved {derived} but the command wrote {written}";
        }
        else if (parseThrown == null || commandThrown == null)
        {
            return $"{name}: the parse threw {parseThrown ?? "nothing"} and the command threw {commandThrown ?? "nothing"}";
        }
        else if (parseThrown != commandThrown)
        {
            return $"{name}: the parse threw {parseThrown} but the command threw {commandThrown}";
        }
        string parseConsole = (string)parse["console"];
        string commandConsole = (string)command["console"];
        if (parseConsole != commandConsole)
            return $"{name}: the parse wrote {parseConsole.Length} bytes of console text and the command wrote {commandConsole.Length}";
        return null;
    }

    /// <summary>
    /// One module through <c>SetupSceneModules</c>, answering what happened. A
    /// module the harness cannot register is recorded rather than thrown: the
    /// cases that do not need it still run, and the recording says which scene
    /// the writer found missing.
    /// </summary>
    static string RegisterModule(Scene scene, IConfigSource config, object module)
    {
        try
        {
            SceneHelpers.SetupSceneModules(scene, config, module);
            return "registered";
        }
        catch (Exception error)
        {
            return error.GetType().FullName + ": " + error.Message;
        }
    }

    /// <summary>
    /// One part through the pin's own test helper, added to the scene so
    /// <c>ArchiveOneRegion</c> reaches it. The helper names the part
    /// <c>&lt;prefix&gt;Part1</c> and gives it
    /// <c>00000000-0000-0000-0000-{tail:X12}</c> at the region origin, so the
    /// member path the writer produces is a function of the helper alone. A
    /// failure is recorded rather than thrown: the case list stays the same and
    /// the recording says what the pin did.
    /// </summary>
    static Dictionary<string, object> PlacePrim(Scene scene)
    {
        var record = new Dictionary<string, object>
        {
            ["helper"] = "SceneHelpers.AddSceneObject",
            ["parts"] = 1,
            ["owner"] = PrimOwner.ToString(),
            ["name_prefix"] = "Box",
            ["uuid_tail"] = "00000000000b",
            ["id"] = "00000000-0000-0000-0000-00000000000b",
            ["name"] = "BoxPart1",
            ["added"] = false,
            ["error"] = null,
        };
        try
        {
            SceneObjectGroup group = SceneHelpers.AddSceneObject(scene, 1, PrimOwner, "Box", 0xb);
            record["name"] = group.Name;
            record["id"] = group.UUID.ToString();
            record["position"] = new[]
            {
                (double)group.AbsolutePosition.X,
                (double)group.AbsolutePosition.Y,
                (double)group.AbsolutePosition.Z,
            };
            record["added"] = true;
            placed = group;
        }
        catch (Exception error)
        {
            record["error"] = error.GetType().FullName + ": " + error.Message;
        }
        return record;
    }

    // ------------------------------------------------------- publish and home

    /// <summary>
    /// The <c>-home</c> value the recorded cases pass. The pin only concatenates
    /// it into the creator data, so it is a fixed URL and not a reachable one.
    /// </summary>
    const string HomeUrl = "https://grid.example/agent/";

    /// <summary>
    /// What the module is seeded with before the cases run: <c>home;First Last</c>
    /// with an empty home URL. <c>AddCreatorUser</c> splits the name on spaces and
    /// takes the empty URL for a local host, which marks the entry tried, so
    /// <c>GetUser</c> answers it from the cache and <c>GetUserName</c> returns
    /// <c>Resident One</c> without reaching an account service.
    /// </summary>
    const string SeedCreatorData = ";Resident One";

    /// <summary>
    /// The name the seed loads. It is what the recorded <c>home</c> documents
    /// carry, so a port that concatenated something else goes red.
    /// </summary>
    const string SeededName = "Resident One";

    /// <summary>
    /// A group id the placed part does not carry. It is set before the cases run
    /// so the recorded <c>plain</c> document holds a non-zero one for
    /// <c>--publish</c> to zero: the part as the pin's helper builds it has the
    /// zero group, and a recording whose <c>plain</c> case already holds the zero
    /// id cannot show that wipe at all.
    /// </summary>
    static readonly UUID PartGroup = new("99999999-9999-4999-8999-999999999999");

    /// <summary>
    /// A local id the placed part does not carry, and the only value in this
    /// recording that is not fixed by the harness. <c>Scene</c> seeds its local
    /// id allocator from <c>Random.Shared</c> (<c>Scene.cs</c> 870), so the id
    /// the pin's helper gives the part differs in every process and
    /// <c>SOPToXml2</c> 1667 writes it into the document: a recording that kept
    /// it could not be answered twice by the same program, which is what
    /// <c>cargo xtask oar-save verify</c> requires. It is set before the cases
    /// run and recorded beside them, the way the fixture's stamp replaces
    /// <c>DateTime.UtcNow</c> in the control files.
    /// </summary>
    const uint PartLocalId = 7331;

    /// <summary>
    /// The placed part's creation time, which the pin's helper sets from
    /// <c>DateTime.Now</c> (<c>SceneObjectPart.cs</c> 485 through <c>Rezzed</c>)
    /// and <c>SOPToXml2</c> 1712 writes as a Unix integer. It is the fixture's
    /// <see cref="Stamp"/> read as that integer, so the recording's one fixed
    /// instant is the same in the control files and in the object documents, and
    /// the two cannot drift apart.
    /// </summary>
    static readonly int PartCreationDate = int.Parse(Stamp);

    /// <summary>
    /// An id the module has never seen, asked about after the cases so the
    /// recording carries <c>GetUserName</c>'s miss answer beside the hit it
    /// carries for the seeded creator. Neither this nor <see cref="PartGroup"/>
    /// is one of the fixture's object ids: the two are used for member names in
    /// the <c>names</c> group, and an id that meant two things in one recording
    /// is an id a reader cannot follow.
    /// </summary>
    static readonly UUID UnseenCreator = new("88888888-8888-4888-8888-888888888888");

    /// <summary>
    /// The object XML the pinned serializer writes for one group under the two
    /// option dictionaries <c>save oar --publish</c> and <c>-home</c> fill, plus
    /// the third state <c>save oar --publish-</c> leaves: <c>wipe-owners</c>
    /// present with <c>false</c>. A fourth case holds <c>home</c> present with the
    /// empty string, which is what <c>save oar --home=</c> parses to and the form
    /// D200 states this writer reproduces. <c>ArchiveWriteRequest.Save</c> calls
    /// <c>serializer.SerializeGroupToXml2(sceneObject, m_options)</c> at 624, and
    /// <c>SOPToXml2</c> reads <c>wipe-owners</c> at 1718–1727 and <c>home</c> at
    /// 1652–1658. Every one of the serializer's eight reads of the key is
    /// <c>options.ContainsKey("wipe-owners")</c> and none reads the value beside
    /// it — as are <c>LandDataSerializer.cs</c>'s three at 200, 203 and 225 — so
    /// the <c>wipe-owners-false</c> case records the document <c>publish</c>
    /// records, and the comparison in
    /// <c>crates/ferroan-scene/src/xml.rs</c> requires the two to be equal.
    ///
    /// Each case records the dictionary, the part's own creator data and its four
    /// owner ids, the name <c>IUserManagement.GetUserName</c> answered for its
    /// creator, the local id and the whole document. The group is the one
    /// <c>ArchiveOneRegion</c> reaches, taken from the scene's entities, and the
    /// module is the one the scene holds, which is the one <c>SOPToXml2</c>
    /// resolves through <c>sop.ParentGroup.Scene</c>.
    ///
    /// The block also records which group that was — its root UUID and its part
    /// count, as <c>root_id</c> and <c>part_count</c> — because the caller takes
    /// the first <c>SceneObjectGroup</c> out of <c>GetEntities()</c> and nothing
    /// else in the block names it. <c>PlacePrim</c> records the id of the group
    /// it placed, so the two together say whether the six documents are about
    /// the prim the fixture says it placed; without them a scene that yielded
    /// another group first would still match every case.
    ///
    /// The prim has no task inventory, so <c>WriteTaskInventory</c>'s own reads of
    /// the same two dictionaries (1907–1914, 1920, 1928, 1934 and 1944) are not
    /// recorded here. The order of the groups is not the obstacle, which an earlier
    /// wording of this comment said it was: this one runs after all four, so an
    /// item built here cannot move what <c>bodies</c>, <c>filters</c>, <c>perms</c>
    /// or <c>tall</c> recorded. The obstacle is the comparison this group feeds.
    /// <c>the_object_writer_matches_the_pin_under_publish_and_home</c> reads the
    /// <c>plain</c> document back with <c>from_xml2</c> and requires that read to
    /// write back byte for byte before it compares any case, and
    /// <c>crates/ferroan-scene/src/xml_read.rs</c> 516 drops <c>OldItemID</c>,
    /// <c>PermsGranter</c>, <c>PermsMask</c> and <c>OwnerChanged</c> while
    /// <c>crates/ferroan-scene/src/xml.rs</c> 598, 606, 607 and 609 write those
    /// four back as the zero id, the zero id, <c>"0"</c> and <c>false</c>. A
    /// recorded item would round trip only if the pin's item held exactly those
    /// four values, and the recording would then prove the writer's constants and
    /// not the port — whether <c>PermissionsMask.ToString()</c> renders a default
    /// mask as <c>0</c> is not measured here. `docs/DECISIONS.md`'s D207 records
    /// the divergence, and closing the recording needs a reader row that carries
    /// the four, not a case added to this group.
    /// </summary>
    static Dictionary<string, object> Serialise(SceneObjectGroup prim, IUserManagement users)
    {
        var block = new Dictionary<string, object>
        {
            ["home"] = HomeUrl,
            ["seed"] = SeedCreatorData,
            ["seeded_name"] = SeededName,
            ["group_id"] = PartGroup.ToString(),
            ["local_id"] = PartLocalId,
            ["creation_date"] = PartCreationDate,
            ["unseen_id"] = UnseenCreator.ToString(),
            ["setup_error"] = null,
            ["unseen_name"] = null,
            ["unseen_error"] = null,
        };
        var cases = new List<Dictionary<string, object>>();
        block["cases"] = cases;
        if (prim == null)
        {
            cases.Add(new Dictionary<string, object> { ["name"] = "no-scene-object-group" });
            return block;
        }
        // Which group this block is about, recorded before any case runs so the
        // comparison can be tied to the prim `PlacePrim` placed. `SceneObjectGroup`
        // exposes its root part's id as `UUID` and its parts as `Parts`.
        block["root_id"] = prim.UUID.ToString();
        block["part_count"] = prim.Parts.Length;
        // Both pieces of harness data go in before any case runs, and before any
        // GetUserName call: AddCreatorUser returns early for an id the cache
        // already holds, and the first miss answers UnknownUMM2 and puts an
        // unknown entry there, so a seed loaded after one cannot take.
        try
        {
            SceneObjectPart part = prim.Parts.Length > 0 ? prim.Parts[0] : null;
            if (part != null)
            {
                part.GroupID = PartGroup;
                part.LocalId = PartLocalId;
                part.CreationDate = PartCreationDate;
                users.AddCreatorUser(part.CreatorID, SeedCreatorData);
            }
        }
        catch (Exception error)
        {
            block["setup_error"] = error.GetType().FullName + ": " + error.Message;
        }

        var plain = new Dictionary<string, object>();
        var publish = new Dictionary<string, object> { ["wipe-owners"] = true };
        // Q677's review FIX. `save oar --publish-` leaves this dictionary — the key
        // present with `false`, which the grammar case `publish-minus` records from
        // the pin's own parse — and the serializer writes the zero ids anyway,
        // because every one of its eleven reads of the key is
        // `options.ContainsKey("wipe-owners")` and none reads the value beside it.
        // The document this case records has to come out the same as `publish`'s,
        // and the Rust comparison requires the two to be equal.
        var wipeFalse = new Dictionary<string, object> { ["wipe-owners"] = false };
        var home = new Dictionary<string, object> { ["home"] = HomeUrl };
        // D200's claim, recorded beside it. The grammar case `home-empty` holds what
        // the pin's own parse answers for `save oar --home=` — this key present with
        // the empty string — and `ExternalRepresentationUtils.CalcCreatorData`
        // 386–389 is `homeURL + ";" + name`, which concatenates an empty string as
        // empty and so answers `;<name>`. D200 states that every string form is
        // faithful here and that the null form alone diverges; this is the pin's
        // document for the empty one, and the Rust comparison requires the writer to
        // answer the same bytes.
        var homeEmpty = new Dictionary<string, object> { ["home"] = "" };
        var both = new Dictionary<string, object> { ["wipe-owners"] = true, ["home"] = HomeUrl };
        cases.Add(SerialiseCase(prim, users, "plain", plain));
        cases.Add(SerialiseCase(prim, users, "publish", publish));
        cases.Add(SerialiseCase(prim, users, "wipe-owners-false", wipeFalse));
        cases.Add(SerialiseCase(prim, users, "home", home));
        cases.Add(SerialiseCase(prim, users, "home-empty", homeEmpty));
        cases.Add(SerialiseCase(prim, users, "publish-and-home", both));

        try
        {
            block["unseen_name"] = users.GetUserName(UnseenCreator);
        }
        catch (Exception error)
        {
            block["unseen_error"] = error.GetType().FullName + ": " + error.Message;
        }
        return block;
    }

    /// <summary>
    /// One group under one option dictionary. Every step records its own failure
    /// rather than throwing: the case list stays the same and the recording says
    /// what the pin did, which is how a harness that cannot answer the creator
    /// name is told apart from one that can.
    /// </summary>
    static Dictionary<string, object> SerialiseCase(
        SceneObjectGroup prim,
        IUserManagement users,
        string name,
        Dictionary<string, object> options)
    {
        SceneObjectPart part = prim.Parts.Length > 0 ? prim.Parts[0] : null;
        var record = new Dictionary<string, object>
        {
            ["name"] = name,
            ["options"] = options,
            ["creator_id"] = part == null ? null : part.CreatorID.ToString(),
            ["creator_data"] = part == null ? null : part.CreatorData,
            ["group_id"] = part == null ? null : part.GroupID.ToString(),
            ["owner_id"] = part == null ? null : part.OwnerID.ToString(),
            ["last_owner_id"] = part == null ? null : part.LastOwnerID.ToString(),
            ["rezzer_id"] = part == null ? null : part.RezzerID.ToString(),
            // `SOPToXml2` 1672 writes the part's own handle, which for a part in
            // a scene is the scene's. Ferroan's writer takes it as a parameter, so
            // the recorded value is what a comparison has to pass.
            ["region_handle"] = part == null ? 0L : (long)part.RegionHandle,
            ["inventory_items"] = part == null ? 0 : part.TaskInventory.Count,
            ["user_name"] = null,
            ["name_error"] = null,
            ["thrown"] = null,
            ["xml"] = null,
        };
        try
        {
            record["user_name"] =
                users == null || part == null ? null : users.GetUserName(part.CreatorID);
        }
        catch (Exception error)
        {
            record["name_error"] = error.GetType().FullName + ": " + error.Message;
        }
        try
        {
            record["xml"] = new SerialiserModule().SerializeGroupToXml2(prim, options);
        }
        catch (Exception error)
        {
            record["thrown"] = error.GetType().FullName + ": " + error.Message;
        }
        return record;
    }    // --------------------------------------------------------------- controls

    /// <summary>
    /// One <c>CreateControlFile</c> call over the scenes named, with the
    /// <c>datetime</c> element stamped.
    /// </summary>
    static Dictionary<string, object> Control(string name, bool multi, bool saveAssets, Scene[] scenes)
    {
        var group = new ArchiveScenesGroup();
        foreach (Scene scene in scenes)
            group.AddScene(scene);
        group.CalcSceneLocations();
        Scene root = scenes.Length > 0 ? scenes[0] : Placed(WestId, "Root", 0, 0, 256);
        var request = new ArchiveWriteRequest(root, new MemoryStream(), Guid.Empty);
        request.MultiRegionFormat = multi;
        request.SaveAssets = saveAssets;

        var placed = new List<Dictionary<string, object>>();
        foreach (Scene scene in scenes)
        {
            placed.Add(new Dictionary<string, object>
            {
                ["id"] = scene.RegionInfo.RegionID.ToString(),
                ["name"] = scene.RegionInfo.RegionName,
                ["loc_x"] = (int)scene.RegionInfo.RegionLocX,
                ["loc_y"] = (int)scene.RegionInfo.RegionLocY,
                ["size_x"] = (int)scene.RegionInfo.RegionSizeX,
                ["size_y"] = (int)scene.RegionInfo.RegionSizeY,
                ["dir"] = group.Regions.Count == 0 ? null : group.GetRegionDir(scene.RegionInfo.RegionID),
            });
        }

        return new Dictionary<string, object>
        {
            ["name"] = name,
            ["multi_region"] = multi,
            ["save_assets"] = saveAssets,
            ["scenes"] = placed,
            ["control"] = StampTime(request.CreateControlFile(group)),
        };
    }

    /// <summary>
    /// The one field of a control file that is not a function of its input:
    /// <c>CreateControlFile</c> writes <c>DateTime.UtcNow</c> into
    /// <c>datetime</c>, so every recording carries the fixed stamp instead.
    /// </summary>
    static string StampTime(string xml)
    {
        return Regex.Replace(xml, "<datetime>\\d+</datetime>", "<datetime>" + Stamp + "</datetime>");
    }

    static Scene Placed(UUID id, string name, uint x, uint y, uint size)
    {
        var info = new RegionInfo
        {
            RegionID = id,
            RegionName = name,
            RegionLocX = x,
            RegionLocY = y,
            RegionSizeX = size,
            RegionSizeY = size,
        };
        return new Scene(info);
    }

    // ------------------------------------------------------------------ names

    /// <summary>
    /// The member names the pinned <c>ArchiveConstants</c> builds. The positions
    /// cover the tie <c>MathF.Round</c> resolves to even, a negative zero, a
    /// coordinate past 999 and one the three-digit field does not hold; the
    /// names cover a double space, a character past ASCII and the empty name.
    /// </summary>
    static List<Dictionary<string, object>> NameCases()
    {
        var records = new List<Dictionary<string, object>>();
        (string Name, Vector3 Position)[] objects =
        {
            ("Box", new Vector3(128f, 64.5f, 0f)),
            ("Two  Spaces", new Vector3(-5f, 0f, 1000f)),
            ("Tie", new Vector3(0.5f, 1.5f, 2.5f)),
            ("Negative zero", new Vector3(-0.5f, -1.5f, 0f)),
            ("Wide", new Vector3(12345f, 0f, 0f)),
            ("é", new Vector3(0f, 0f, 0f)),
            ("", new Vector3(0f, 0f, 0f)),
        };
        for (int i = 0; i < objects.Length; i++)
        {
            (string name, Vector3 position) = objects[i];
            UUID id = i % 2 == 0 ? ObjectA : ObjectB;
            records.Add(new Dictionary<string, object>
            {
                ["kind"] = "object",
                ["object_name"] = name,
                ["id"] = id.ToString(),
                ["position"] = new[] { (double)position.X, (double)position.Y, (double)position.Z },
                ["filename"] = ArchiveConstants.CreateOarObjectFilename(name, id, position),
                ["path"] = ArchiveConstants.CreateOarObjectPath(name, id, position),
            });
        }
        foreach (UUID parcel in new[] { ParcelA, ParcelB })
        {
            records.Add(new Dictionary<string, object>
            {
                ["kind"] = "landdata",
                ["id"] = parcel.ToString(),
                ["path"] = ArchiveConstants.CreateOarLandDataPath(new LandData { GlobalID = parcel }),
            });
        }
        return records;
    }

    // ------------------------------------------------- bodies, filters, perms

    /// <summary>The estate owner the permission runs set, distinct from every
    /// part owner but one, so the Owner class comes from ownership alone.</summary>
    static readonly UUID EstatePermOwner = new("99999999-9999-4999-8999-999999999999");

    /// <summary>The group the membership proxy answers for, checked against the
    /// estate owner alone.</summary>
    static readonly UUID PermGroup = new("88888888-8888-4888-8888-888888888888");

    /// <summary>A part owner that is neither the estate owner nor a creator in
    /// these cases.</summary>
    static readonly UUID Stranger = new("77777777-7777-4777-8777-777777777777");

    /// <summary>The SHA-256 of one member body, lowercase hex. A 256-square
    /// terrain member is 262,144 bytes, so the fixture carries the digest and
    /// the cells it names, not the whole body.</summary>
    static string Digest(byte[] body) =>
        Convert.ToHexString(SHA256.HashData(body)).ToLowerInvariant();

    /// <summary>
    /// The cells the recording names from a written terrain member, as
    /// `{index, bits}` pairs. The index is `y * width + x`, the order
    /// `RAW32.SaveStream` writes and `Heightmap` stores, so an encoder that
    /// transposed the two axes changes these bits.
    /// </summary>
    static List<Dictionary<string, object>> RecordedCells(
        byte[] body, int width, (int X, int Y)[] picks)
    {
        var cells = new List<Dictionary<string, object>>();
        if (body.Length == 0)
        {
            return cells;
        }
        foreach ((int x, int y) in picks)
        {
            int index = y * width + x;
            float value = BitConverter.ToSingle(body, index * 4);
            cells.Add(new Dictionary<string, object>
            {
                ["index"] = index,
                ["bits"] = BitConverter.SingleToUInt32Bits(value).ToString("x8"),
            });
        }
        return cells;
    }

    /// <summary>
    /// One deterministic terrain: a member of `constant` with `overrides` at
    /// their cells, installed through the pin's own
    /// `ITerrainModule.LoadFromStream`. The member is the full region size and
    /// the displacement is zero, so the merge overwrites every cell and the
    /// channel after this call is the input. The heights are recorded as float
    /// bits, which a double cannot carry exactly.
    /// </summary>
    static Dictionary<string, object> InstallTerrain(
        Scene scene, float constant, (int X, int Y, float Height)[] overrides)
    {
        int size = (int)scene.RegionInfo.RegionSizeX;
        using var stream = new MemoryStream();
        using (var writer = new BinaryWriter(stream, Encoding.UTF8, leaveOpen: true))
        {
            for (int y = 0; y < size; y++)
            {
                for (int x = 0; x < size; x++)
                {
                    int found = Array.FindIndex(overrides, o => o.X == x && o.Y == y);
                    writer.Write(found >= 0 ? overrides[found].Height : constant);
                }
            }
        }
        stream.Position = 0;
        scene.RequestModuleInterface<ITerrainModule>().LoadFromStream("terrain.r32", stream);
        var recorded = overrides
            .Select(o => new object[] { o.X, o.Y, BitConverter.SingleToUInt32Bits(o.Height).ToString("x8") })
            .ToList<object>();
        return new Dictionary<string, object>
        {
            ["constant_bits"] = BitConverter.SingleToUInt32Bits(constant).ToString("x8"),
            ["overrides"] = recorded,
            ["width"] = size,
        };
    }

    /// <summary>
    /// One save run whose `terrains/` and `objects/` bodies are recorded: the
    /// terrain member as its byte count, its SHA-256 and the named cells, and
    /// each object member as its text when `objectText` is set. The
    /// `settings/` and `landdata/` members stay path-and-kind only; their
    /// bodies belong to P5.66, and a recording of them here would go red on
    /// that row's own change. Everything else is what
    /// <see cref="RunSave"/> records, control file stamped included.
    /// </summary>
    static Dictionary<string, object> RunSaveBodies(
        string name, string scratch, ArchiverModule archiver, string[] args,
        int width, (int X, int Y)[] picks, bool objectText)
    {
        string dir = Path.Combine(scratch, name);
        Directory.CreateDirectory(dir);
        var members = new List<Dictionary<string, object>>();
        string thrown = null;
        string console;
        var captured = new StringWriter();
        TextWriter previous = Console.Out;
        Directory.SetCurrentDirectory(dir);
        Progress("save " + name);
        try
        {
            Console.SetOut(captured);
            archiver.HandleSaveOarConsoleCommand("save oar", args);
        }
        catch (Exception error)
        {
            thrown = error.GetType().FullName + ": " + error.Message;
        }
        finally
        {
            Console.SetOut(previous);
            Directory.SetCurrentDirectory(AppContext.BaseDirectory);
        }
        console = captured.ToString();
        Progress("save " + name + " returned");

        string[] writtenFiles = Directory.GetFiles(dir, "*.oar");
        string file = writtenFiles.Length == 1 ? Path.GetFileName(writtenFiles[0]) : null;
        bool exists = file != null;
        if (exists)
        {
            using var gzip = new System.IO.Compression.GZipStream(
                File.OpenRead(Path.Combine(dir, file)),
                System.IO.Compression.CompressionMode.Decompress);
            var reader = new TarArchiveReader(gzip);
            while (true)
            {
                byte[] body;
                string path;
                TarArchiveReader.TarEntryType kind;
                try
                {
                    body = reader.ReadEntry(out path, out kind);
                }
                catch (Exception)
                {
                    // The terminator a complete archive answers null with; a
                    // header the reader cannot finish ends the list the same way.
                    break;
                }
                if (body == null)
                {
                    break;
                }
                var member = new Dictionary<string, object>
                {
                    ["path"] = path,
                    ["kind"] = kind.ToString(),
                };
                if (path == ArchiveConstants.CONTROL_FILE_PATH)
                {
                    member["control"] = body == null ? null : StampTime(Encoding.UTF8.GetString(body));
                }
                else if (path.StartsWith(ArchiveConstants.TERRAINS_PATH, StringComparison.Ordinal))
                {
                    member["bytes"] = body.Length;
                    member["digest"] = Digest(body);
                    member["cells"] = RecordedCells(body, width, picks);
                }
                else if (path.StartsWith(ArchiveConstants.OBJECTS_PATH, StringComparison.Ordinal)
                    && objectText)
                {
                    // `TarArchiveWriter.WriteFile(string, string)` writes
                    // `Util.UTF8NoBomEncoding`, so the text is the member's bytes.
                    member["text"] = Encoding.UTF8.GetString(body);
                }
                members.Add(member);
            }
            reader.Close();
        }

        return new Dictionary<string, object>
        {
            ["name"] = name,
            ["args"] = args,
            ["thrown"] = thrown,
            ["console"] = console,
            ["written"] = file,
            ["exists"] = exists,
            ["members"] = members,
        };
    }

    /// <summary>
    /// The `bodies` group: a deterministic terrain and the object XML the pin
    /// writes for the recording's own prim. BoxPart1 went in before this group
    /// through <see cref="PlacePrim"/>, and two of its fields are not
    /// deterministic for a second run of the same line: its `CreationDate` is
    /// the wall clock at that moment (`SceneObjectPart.cs` 461 and 485) and
    /// its `LocalId` comes from a counter the scene seeds randomly
    /// (`Scene.cs` 870, `AllocateLocalId`). The run pins both — the stamp for
    /// the date, `1` for the id — before it saves; every other field is
    /// deterministic for a part built by the pin's own helper.
    /// </summary>
    static Dictionary<string, object> BodyCase(
        string scratch, ArchiverModule archiver, Scene scene)
    {
        var terrain = InstallTerrain(scene, 20.0f, new (int, int, float)[]
        {
            // (3,4) and (4,3) carry different heights so a transposed encoder
            // changes the recorded cells; 4094.9f is the highest cell that
            // still passes the save gate, `(int)max + 1` being 4095 there.
            (3, 4, 12.5f),
            (4, 3, 13.75f),
            (100, 100, -12.5f),
            (250, 251, 4094.9f),
        });
        int pinned = 0;
        foreach (SceneObjectGroup group in scene.GetEntities().OfType<SceneObjectGroup>())
        {
            if (group.Name == "BoxPart1")
            {
                group.RootPart.CreationDate = int.Parse(Stamp, CultureInfo.InvariantCulture);
                group.RootPart.LocalId = 1;
                pinned++;
            }
        }
        if (pinned != 1)
        {
            throw new InvalidOperationException(
                $"expected exactly one BoxPart1 in the scene, found {pinned}");
        }
        var picks = new (int X, int Y)[]
        {
            (0, 0), (255, 0), (0, 255), (255, 255), (127, 128), (128, 127),
            (3, 4), (4, 3), (100, 100), (250, 251),
        };
        var save = RunSaveBodies(
            "bodies", scratch, archiver, new[] { "save", "oar", "--noassets" },
            (int)scene.RegionInfo.RegionSizeX, picks, objectText: true);
        return new Dictionary<string, object>
        {
            ["terrain"] = terrain,
            // The `RegionHandle` element carries it: the scene's, which
            // `AddNewSceneObject` assigned to the part (SceneObjectGroup.cs
            // 2381), and the one id the Phase 2 reader does not keep.
            ["region_handle"] = scene.RegionInfo.RegionHandle.ToString(CultureInfo.InvariantCulture),
            ["creation_stamp"] = int.Parse(Stamp, CultureInfo.InvariantCulture),
            ["save"] = save,
        };
    }

    /// <summary>
    /// `EntityBase.IsDeleted`'s auto-property backing field. The setter is
    /// `protected internal`, so the oracle reaches the field by name and walks
    /// the hierarchy for it; a rename in the reference turns the run red here
    /// rather than silently recording an unmarked group.
    /// </summary>
    static readonly FieldInfo DeletedField = FindDeletedField();

    static FieldInfo FindDeletedField()
    {
        for (Type type = typeof(SceneObjectGroup); type != null; type = type.BaseType)
        {
            FieldInfo field = type.GetField(
                "<IsDeleted>k__BackingField", BindingFlags.Instance | BindingFlags.NonPublic);
            if (field != null)
            {
                return field;
            }
        }
        throw new InvalidOperationException("EntityBase.IsDeleted has no backing field to set");
    }

    /// <summary>
    /// The <c>Scene.m_AssetService</c> field (Scene.cs 335) behind the
    /// <c>AssetService</c> property (609–623). The property resolves
    /// <c>RequestModuleInterface</c> only while the field is null and then
    /// caches what it found, and every save touches the property before its
    /// members are written — the gatherer is built from <c>scene.AssetService</c>
    /// at ArchiveWriteRequest.cs 253, outside the <c>SaveAssets</c> gate — so by
    /// the time the asset cases run, the scene caches the connector
    /// <c>SceneHelpers.SetupScene</c> registered. Registering a second service
    /// replaces the module entry, not the cached field, and both readers of the
    /// property (the gatherer at 253 and <c>AssetsRequest</c> at 193) would keep
    /// querying the connector. The cases overwrite the field; a rename in the
    /// reference turns the run red here rather than silently recording the
    /// connector's answers, the way <see cref="DeletedField"/> does.
    /// </summary>
    static readonly FieldInfo AssetServiceField = FindAssetServiceField();

    static FieldInfo FindAssetServiceField()
    {
        for (Type type = typeof(Scene); type != null; type = type.BaseType)
        {
            FieldInfo field = type.GetField(
                "m_AssetService", BindingFlags.Instance | BindingFlags.NonPublic);
            if (field != null)
            {
                return field;
            }
        }
        throw new InvalidOperationException("Scene has no m_AssetService field to set");
    }

    /// <summary>
    /// One prim through the pin's own helper with one mark the archive filter
    /// reads: none, an attachment, a temporary root flag, an in-transit group
    /// or a deleted entity. The state the pin then reports is recorded with
    /// it, so the recording says what the writer saw and not only what this
    /// method meant to set.
    /// </summary>
    static Dictionary<string, object> PlaceMarked(
        Scene scene, string prefix, int tail, string mark)
    {
        SceneObjectGroup group = SceneHelpers.AddSceneObject(scene, 1, PrimOwner, prefix, tail);
        group.RootPart.CreationDate = int.Parse(Stamp, CultureInfo.InvariantCulture);
        switch (mark)
        {
            case null:
                break;
            case "attachment":
                group.IsAttachment = true;
                break;
            case "temporary":
                group.RootPart.Flags |= PrimFlags.TemporaryOnRez;
                break;
            case "in-transit":
                group.inTransit = true;
                break;
            case "deleted":
                DeletedField.SetValue(group, true);
                break;
            default:
                throw new InvalidOperationException("unknown mark " + mark);
        }
        return new Dictionary<string, object>
        {
            ["name"] = group.Name,
            ["id"] = group.UUID.ToString(),
            ["position"] = new object[]
            {
                (double)group.AbsolutePosition.X,
                (double)group.AbsolutePosition.Y,
                (double)group.AbsolutePosition.Z,
            },
            ["mark"] = mark,
            ["root_flags"] = (uint)group.RootPart.Flags,
            ["is_attachment"] = group.IsAttachment,
            ["is_temporary"] = group.IsTemporary,
            ["in_transit"] = group.inTransit,
            ["is_deleted"] = (bool)DeletedField.GetValue(group),
        };
    }

    /// <summary>
    /// The `filters` group: one unmarked prim and one per mark, then a save.
    /// The member list is the observation — which of the six the writer holds.
    /// </summary>
    static Dictionary<string, object> FilterCase(
        string scratch, ArchiverModule archiver, Scene scene)
    {
        var prims = new List<Dictionary<string, object>>();
        foreach ((string prefix, int tail, string mark) in new (string, int, string)[]
        {
            ("Keep", 0xc, null),
            ("Attach", 0xd, "attachment"),
            ("Temp", 0xe, "temporary"),
            ("Transit", 0xf, "in-transit"),
            ("Deleted", 0x10, "deleted"),
        })
        {
            prims.Add(PlaceMarked(scene, prefix, tail, mark));
        }
        var save = RunSave("filters", scratch, archiver, new[] { "save", "oar", "--noassets" });
        return new Dictionary<string, object> { ["prims"] = prims, ["save"] = save };
    }

    /// <summary>
    /// The `perms` group: a known estate owner, a groups proxy answering
    /// membership for one group and that owner alone, and the pin's own
    /// `DefaultPermissionsModule` registered on the scene. Every prim already
    /// in the scene is snapshotted with the class the module answers for it,
    /// and five saves run under `--perm` values that carry different letters.
    /// The member lists are the observation: which prims
    /// `CanUserArchiveObject` (ArchiveWriteRequest.cs 352–421) lets through
    /// for each filter.
    /// </summary>
    static Dictionary<string, object> PermCases(
        string scratch, ArchiverModule archiver, Scene scene, IConfigSource config)
    {
        scene.RegionInfo.EstateSettings.EstateOwner = EstatePermOwner;
        scene.RegisterModuleInterface<IGroupsModule>(InputProxy.For<IGroupsModule>((m, a) =>
            m == "GetMembershipData"
                ? ((UUID)a[0] == PermGroup && (UUID)a[1] == EstatePermOwner
                    ? new GroupMembershipData { GroupPowers = 0 }
                    : null)
                : throw new InvalidOperationException("unexpected fixture input: " + m)));
        var module = new DefaultPermissionsModule();
        module.Initialise(config);
        module.AddRegion(scene);
        if (scene.RequestModuleInterface<IPermissionsModule>() == null)
        {
            throw new InvalidOperationException("DefaultPermissionsModule did not register");
        }

        // `ArchiveWriteRequest.cs` 39 aliases the same way: OpenMetaverse also
        // declares a PermissionMask, and the gate reads the Framework one.
        uint copy = (uint)OpenSim.Framework.PermissionMask.Copy;
        uint transfer = (uint)OpenSim.Framework.PermissionMask.Transfer;
        foreach ((string prefix, int tail, UUID owner, UUID group, UUID creator,
            uint baseMask, uint groupMask, uint everyoneMask) in new
            (string, int, UUID, UUID, UUID, uint, uint, uint)[]
        {
            ("OwnCT", 0x11, EstatePermOwner, UUID.Zero, UUID.Zero, copy | transfer, 0, 0),
            ("OwnC", 0x12, EstatePermOwner, UUID.Zero, UUID.Zero, copy, 0, 0),
            ("OwnT", 0x13, EstatePermOwner, UUID.Zero, UUID.Zero, transfer, 0, 0),
            // Group class with nothing in either mask but Everyone-Copy: the
            // special case at 392–393 makes Transfer from it, so this prim
            // survives C, T and CT while GrpCopy survives C alone.
            ("GrpEveryoneCopy", 0x14, Stranger, PermGroup, UUID.Zero, 0, 0, copy),
            ("GrpCopy", 0x15, Stranger, PermGroup, UUID.Zero, 0, copy, 0),
            ("EveryCopy", 0x16, Stranger, UUID.Zero, UUID.Zero, 0, 0, copy),
            ("EveryNone", 0x17, Stranger, UUID.Zero, UUID.Zero, 0, 0, 0),
            // The creator special case at 401–404: no mask anywhere, but the
            // estate owner created it, so CT keeps it.
            ("CreatorOverride", 0x18, Stranger, UUID.Zero, EstatePermOwner, 0, 0, 0),
            // The Owner exclusion in the special case at 391–393: the estate
            // owner owns it, so the module answers Owner; the creator is not
            // the estate owner, so 401–404 does not fire; BaseMask carries
            // Copy only and EveryoneMask carries Copy, which must NOT become
            // Transfer for an Owner. The pin therefore omits it under T and
            // CT and keeps it under C — the mask the pin's comment says the
            // viewer does not honour for the owner.
            ("OwnEveryCopy", 0x19, EstatePermOwner, UUID.Zero, UUID.Zero, copy, 0, copy),
        })
        {
            SceneObjectGroup placed = SceneHelpers.AddSceneObject(scene, 1, owner, prefix, tail);
            placed.RootPart.CreationDate = int.Parse(Stamp, CultureInfo.InvariantCulture);
            placed.RootPart.BaseMask = baseMask;
            placed.RootPart.OwnerMask = copy;
            placed.RootPart.GroupMask = groupMask;
            placed.RootPart.EveryoneMask = everyoneMask;
            placed.RootPart.GroupID = group;
            placed.RootPart.CreatorID = creator;
        }

        var entities = EntitySnapshot(scene, module, EstatePermOwner);
        var saves = new List<Dictionary<string, object>>();
        foreach ((string name, string[] args) in new (string, string[])[]
        {
            ("perm-CT", new[] { "save", "oar", "--noassets", "--perm=CT" }),
            ("perm-C", new[] { "save", "oar", "--noassets", "--perm=C" }),
            ("perm-T", new[] { "save", "oar", "--noassets", "--perm=T" }),
            ("perm-full", new[] { "save", "oar", "--noassets", "--perm=full" }),
            ("perm-none", new[] { "save", "oar", "--noassets" }),
        })
        {
            var run = RunSave(name, scratch, archiver, args);
            saves.Add(new Dictionary<string, object>
            {
                ["name"] = name,
                ["args"] = args,
                ["thrown"] = run["thrown"],
                ["members"] = run["members"],
            });
        }
        return new Dictionary<string, object>
        {
            ["estate_owner"] = EstatePermOwner.ToString(),
            ["perm_group"] = PermGroup.ToString(),
            ["entities"] = entities,
            ["saves"] = saves,
        };
    }

    /// <summary>
    /// Every group in the scene as the permission recording needs it: the ids
    /// and positions the member names come from, the masks and creator the
    /// gate reads, the class the pin's module answers for the estate owner,
    /// and the four states the filter omits on.
    /// </summary>
    static List<Dictionary<string, object>> EntitySnapshot(
        Scene scene, IPermissionsModule module, UUID estateOwner)
    {
        var entities = new List<Dictionary<string, object>>();
        foreach (SceneObjectGroup group in scene.GetEntities().OfType<SceneObjectGroup>())
        {
            SceneObjectPart root = group.RootPart;
            entities.Add(new Dictionary<string, object>
            {
                ["name"] = group.Name,
                ["id"] = group.UUID.ToString(),
                ["position"] = new object[]
                {
                    (double)group.AbsolutePosition.X,
                    (double)group.AbsolutePosition.Y,
                    (double)group.AbsolutePosition.Z,
                },
                ["owner"] = root.OwnerID.ToString(),
                ["group_id"] = root.GroupID.ToString(),
                ["creator"] = root.CreatorID.ToString(),
                ["base_mask"] = root.BaseMask,
                ["owner_mask"] = root.OwnerMask,
                ["group_mask"] = root.GroupMask,
                ["everyone_mask"] = root.EveryoneMask,
                ["permission_class"] = module == null
                    ? null
                    : module.GetPermissionClass(estateOwner, root).ToString(),
                ["is_attachment"] = group.IsAttachment,
                ["is_temporary"] = group.IsTemporary,
                ["in_transit"] = group.inTransit,
                ["is_deleted"] = (bool)DeletedField.GetValue(group),
                ["root_flags"] = (uint)root.Flags,
            });
        }
        return entities;
    }

    /// <summary>
    /// The `tall` group, TB198 at the writer: one cell at 4095 m, where
    /// `TerrainChannel.MaxHeight()` is `(int)max + 1` = 4096 and the gate at
    /// `TerrainModule.SaveToStream` 566–571 (`SupportedHeight > MaxHeight`)
    /// is `4096 > 4096`, false. The pin writes the `terrains/` member with no
    /// bytes and the archive still completes; D180 records Ferroan's deviation
    /// from that member, and the gated `load-terrain` run below is its
    /// evidence.
    /// </summary>
    static Dictionary<string, object> TallCase(
        string scratch, ArchiverModule archiver, Scene scene)
    {
        var terrain = InstallTerrain(scene, 20.0f, new (int, int, float)[] { (3, 4, 4095.0f) });
        var picks = new (int X, int Y)[] { (3, 4), (0, 0) };
        var save = RunSaveBodies(
            "tall", scratch, archiver, new[] { "save", "oar", "--noassets" },
            (int)scene.RegionInfo.RegionSizeX, picks, objectText: false);
        return new Dictionary<string, object> { ["terrain"] = terrain, ["save"] = save };
    }

    // ---------------------------------------------------------- load-terrain

    /// <summary>
    /// The D180 evidence: the `terrains/` `.r32` member of an archive Ferroan
    /// wrote, loaded through the pin's own `RAW32.LoadStream` — the call TB198
    /// records a zero-length member throwing `EndOfStreamException` in, and
    /// the one `ArchiveReadRequest.LoadTerrain` reaches through
    /// `ITerrainModule.LoadFromStream` — with every cell answered as its float
    /// bits. The RAW32, TerrainModule, TerrainChannel and ArchiveReadRequest
    /// sources are byte-identical at Pin9 `41f18f983b` and Pin10
    /// `7dbaf74dd6`, so this is the load the row's "a member Pin9 can load"
    /// names; the blob ids are recorded in docs/found/Q678.md.
    /// </summary>
    static int LoadTerrain(string archive, string revision)
    {
        string mismatch = ReferenceMismatch(revision);
        if (mismatch != null)
        {
            Console.Error.WriteLine("oar-save: " + mismatch);
            return 2;
        }
        if (!File.Exists(archive))
        {
            Console.Error.WriteLine($"oar-save: missing archive {archive}");
            return 2;
        }

        byte[] member = null;
        string memberPath = null;
        using (var gzip = new System.IO.Compression.GZipStream(
                   File.OpenRead(archive),
                   System.IO.Compression.CompressionMode.Decompress))
        {
            var reader = new TarArchiveReader(gzip);
            while (true)
            {
                byte[] body;
                string path;
                TarArchiveReader.TarEntryType kind;
                try
                {
                    body = reader.ReadEntry(out path, out kind);
                }
                catch (Exception)
                {
                    break;
                }
                if (body == null)
                {
                    break;
                }
                if (path != null
                    && path.StartsWith(ArchiveConstants.TERRAINS_PATH, StringComparison.Ordinal)
                    && path.EndsWith(".r32", StringComparison.Ordinal))
                {
                    member = body;
                    memberPath = path;
                }
            }
            reader.Close();
        }

        if (member == null)
        {
            Console.Error.WriteLine($"oar-save: no {ArchiveConstants.TERRAINS_PATH} .r32 member in {archive}");
            return 1;
        }

        var result = new Dictionary<string, object>
        {
            ["archive"] = Path.GetFullPath(archive),
            ["member"] = memberPath,
            ["bytes"] = member.Length,
        };
        try
        {
            var raw = new RAW32();
            ITerrainChannel channel;
            using (var input = new MemoryStream(member, writable: false))
            {
                channel = raw.LoadStream(input);
            }
            var cells = new List<uint>();
            for (int y = 0; y < channel.Height; y++)
            {
                for (int x = 0; x < channel.Width; x++)
                {
                    cells.Add(BitConverter.SingleToUInt32Bits(channel[x, y]));
                }
            }
            result["loaded"] = true;
            result["width"] = channel.Width;
            result["height"] = channel.Height;
            result["cells"] = cells;
        }
        catch (Exception error)
        {
            result["loaded"] = false;
            result["error"] = error.GetType().FullName + ": " + error.Message;
        }
        Console.WriteLine(JsonSerializer.Serialize(result));
        return 0;
    }

    // -------------------------------------------------------- asset members

    /// <summary>
    /// The ids the asset cases seed. <c>AssetSkipped</c> is
    /// <c>UuidGatherer.ToSkip</c>'s first literal (UuidGatherer.cs 55), which
    /// <c>AddForInspection</c> refuses without counting an error (330–331);
    /// <c>AssetMissing</c> is seeded as a part's collision sound and the
    /// scripted service answers nothing for it, which is the pin's null asset
    /// (AssetsRequest.cs 146–150) recorded and not fatal.
    /// <c>AssetNormMap</c> and <c>AssetSpecMap</c> are the legacy materials the
    /// part's <c>DynAttrs</c> store carries and
    /// <c>RecordMaterialsUuids</c> (UuidGatherer.cs 711–766) gathers as
    /// textures. <c>AssetDecoyMaterials</c> sits in a second store of the same
    /// namespace under the same <c>Materials</c> key: the pin's
    /// <c>TryGetStore("OpenSim", "Materials")</c> (717) never opens it, so a
    /// gather that read any <c>Materials</c> array it found rather than the one
    /// named store would ask for this id too and the recording would carry an
    /// ask and a member the pin never made.
    /// </summary>
    static readonly UUID AssetTexture = new("aaaaaaaa-0000-4000-8000-0000000000a1");
    static readonly UUID AssetSound = new("aaaaaaaa-0000-4000-8000-0000000000a2");
    static readonly UUID AssetMissing = new("aaaaaaaa-0000-4000-8000-0000000000a3");
    static readonly UUID AssetNormMap = new("aaaaaaaa-0000-4000-8000-0000000000a4");
    static readonly UUID AssetSpecMap = new("aaaaaaaa-0000-4000-8000-0000000000a5");
    static readonly UUID AssetDecoyMaterials = new("aaaaaaaa-0000-4000-8000-0000000000a6");
    static readonly UUID AssetSkipped = new("11111111-1111-0000-0000-000100bba000");

    /// <summary>
    /// The group <c>PlacePrim</c> added, so the asset cases can seed the ids the
    /// gatherer reads off it. Null when the helper failed.
    /// </summary>
    static SceneObjectGroup placed;

    /// <summary>
    /// Q679: the <c>assets/</c> members the pinned writer produces. Two parts
    /// are seeded — the one <c>PlacePrim</c> added, whose default texture, sound
    /// and collision sound the gatherer reads (UuidGatherer.cs 382–430), and a
    /// second whose default texture is in <c>ToSkip</c> — and each save runs a
    /// console line with and without <c>--noassets</c>. This group runs last, so
    /// the second part cannot reach the entity walk the groups above record, and
    /// every other group in the scene is deleted first: those prims carry the
    /// shape default's plywood texture (<c>PrimitiveBaseShape.cs</c> 81, 236),
    /// which the gatherer would collect from each of them, and the recording's
    /// asset contribution is then the two seeded parts alone — the scene the
    /// Rust replay rebuilds. The scripted asset service replaces the scene's own
    /// through the cached field (<see cref="AssetServiceField"/>), or the save
    /// would keep querying the connector <c>SceneHelpers</c> registered and the
    /// recording would show no ask at all.
    /// </summary>
    static Dictionary<string, object> AssetCases(
        string scratch, ArchiverModule archiver, Scene scene)
    {
        var assets = new ScriptedAssets();
        scene.RegisterModuleInterface<IAssetService>(assets);
        AssetServiceField.SetValue(scene, assets);
        assets.Seed(AssetTexture, (sbyte)AssetType.Texture, Encoding.UTF8.GetBytes("texture-bytes"));
        assets.Seed(AssetSound, (sbyte)AssetType.Sound, Encoding.UTF8.GetBytes("sound-bytes"));
        assets.Seed(AssetNormMap, (sbyte)AssetType.Texture, Encoding.UTF8.GetBytes("norm-map-bytes"));
        assets.Seed(AssetSpecMap, (sbyte)AssetType.Texture, Encoding.UTF8.GetBytes("spec-map-bytes"));
        assets.Seed(
            AssetDecoyMaterials, (sbyte)AssetType.Texture, Encoding.UTF8.GetBytes("decoy-bytes"));

        var seeded = new List<Dictionary<string, object>>();
        string seededError = null;
        SceneObjectGroup skip = null;
        string dynAttrsXml = null;
        try
        {
            if (placed != null)
            {
                placed.RootPart.Shape.TextureEntry =
                    new Primitive.TextureEntry(AssetTexture).GetBytes();
                placed.RootPart.Sound = AssetSound;
                placed.RootPart.CollisionSound = AssetMissing;
                dynAttrsXml = SeedLegacyMaterials(placed);
                seeded.Add(Seeded(placed, AssetTexture, AssetSound, AssetMissing, dynAttrsXml));
            }
            // A free tail: `filters` holds 0xc–0x10 and `perms` 0x11–0x19, and a
            // duplicate tail's group never joins the scene — `AddNewSceneObject`
            // answers false against an existing entity (SceneGraph.cs 540ff) —
            // which once recorded a part the archive then did not hold.
            skip = SceneHelpers.AddSceneObject(scene, 1, PrimOwner, "Skip", 0x1a);
            skip.RootPart.Shape.TextureEntry = new Primitive.TextureEntry(AssetSkipped).GetBytes();
            seeded.Add(Seeded(skip, AssetSkipped, UUID.Zero, UUID.Zero));
        }
        catch (Exception error)
        {
            seededError = error.GetType().FullName + ": " + error.Message;
        }

        var removed = new List<Dictionary<string, object>>();
        string removedError = null;
        try
        {
            foreach (SceneObjectGroup group in scene.GetEntities().OfType<SceneObjectGroup>().ToList())
            {
                if ((placed != null && group.UUID == placed.UUID)
                    || (skip != null && group.UUID == skip.UUID))
                {
                    continue;
                }
                removed.Add(new Dictionary<string, object>
                {
                    ["name"] = group.Name,
                    ["id"] = group.UUID.ToString(),
                });
                scene.DeleteSceneObject(group, true);
            }
        }
        catch (Exception error)
        {
            removedError = error.GetType().FullName + ": " + error.Message;
        }
        int remainingGroups = scene.GetEntities().Count(entity => entity is SceneObjectGroup);

        var saves = new List<Dictionary<string, object>>
        {
            RunSave("assets-on", scratch, archiver, new[] { "save", "oar" }),
            RunSave("assets-noassets", scratch, archiver, new[] { "save", "oar", "--noassets" }),
        };
        Progress("assets");

        return new Dictionary<string, object>
        {
            ["seeded"] = seeded,
            ["seed_error"] = seededError,
            ["removed"] = removed,
            ["removed_error"] = removedError,
            ["remaining_groups"] = remainingGroups,
            ["texture"] = AssetTexture.ToString(),
            ["sound"] = AssetSound.ToString(),
            ["missing"] = AssetMissing.ToString(),
            ["norm_map"] = AssetNormMap.ToString(),
            ["spec_map"] = AssetSpecMap.ToString(),
            ["decoy_store"] = "MaterialsDecoy",
            ["decoy"] = AssetDecoyMaterials.ToString(),
            ["skipped"] = AssetSkipped.ToString(),
            ["asked"] = assets.Asked,
            ["saves"] = saves,
        };
    }

    // --------------------------------------------------- region-side assets

    /// <summary>
    /// Q680's ids. <c>Terrain1</c> and <c>Terrain3</c> are the
    /// <c>RegionSettings.TerrainTexture1</c> and <c>_3</c> the block reads
    /// (ArchiveWriteRequest.cs 302–312); <c>TerrainPbr2</c> is a
    /// <c>TerrainPBR2</c> the block queues for inspection (314–324) and seeds
    /// as an <c>OSMaterial</c>, so the member is named by the type the asset
    /// service answered and not by a guess. <c>Terrain3</c> is seeded with
    /// nothing, so its not-found path (AssetsRequest.cs 146–150) is recorded.
    /// The environment ids are the three frames' own; both sky frames leave
    /// <c>bloom_id</c> at the <c>SkyData</c> default
    /// <c>3c59f7fe-9dc8-47f9-8aaf-a9dd1fbc3bef</c>, a <c>UuidGatherer.ToSkip</c>
    /// literal that <c>Util.AddToGatheredIds</c> (Util.cs 3704–3709) still
    /// writes because it checks nothing but zero, and the dictionary holds it
    /// once, at the first frame's position. <c>ParcelMedia</c> is parcel A's
    /// <c>LandData.MediaID</c> (336–337).
    /// </summary>
    static readonly UUID Terrain1 = new("68000001-0000-4000-8000-000000000001");
    static readonly UUID TerrainPbr2 = new("68000002-0000-4000-8000-000000000002");
    static readonly UUID Terrain3 = new("68000003-0000-4000-8000-000000000003");
    static readonly UUID EnvWaterNormal = new("68000010-0000-4000-8000-000000000010");
    static readonly UUID EnvWaterTransp = new("68000011-0000-4000-8000-000000000011");
    static readonly UUID EnvZSkyCloud = new("68000012-0000-4000-8000-000000000012");
    static readonly UUID EnvZSkyHalo = new("68000013-0000-4000-8000-000000000013");
    static readonly UUID EnvZSkyMoon = new("68000014-0000-4000-8000-000000000014");
    static readonly UUID EnvZSkyRainbow = new("68000015-0000-4000-8000-000000000015");
    static readonly UUID EnvZSkySun = new("68000016-0000-4000-8000-000000000016");
    static readonly UUID EnvBSkyCloud = new("68000017-0000-4000-8000-000000000017");
    static readonly UUID EnvBSkyHalo = new("68000018-0000-4000-8000-000000000018");
    static readonly UUID EnvBSkyMoon = new("68000019-0000-4000-8000-000000000019");
    static readonly UUID EnvBSkyRainbow = new("6800001a-0000-4000-8000-00000000001a");
    static readonly UUID EnvBSkySun = new("6800001b-0000-4000-8000-00000000001b");
    static readonly UUID ParcelEnvNormal = new("68000020-0000-4000-8000-000000000020");
    static readonly UUID ParcelMedia = new("68000021-0000-4000-8000-000000000021");

    /// <summary>
    /// Q680 (P5.65a): the terrain-texture, PBR, environment and parcel-media
    /// block <c>ArchiveOneRegion</c> runs beside the object walk
    /// (<c>ArchiveWriteRequest.cs</c> 299–338), over the scene Q679 left. The
    /// group runs last because it changes the region settings, the region
    /// environment and a parcel's land data. Three saves are recorded:
    /// <c>region-defaults</c> over the scene before the change — every input
    /// at its default, so the block adds nothing and the member list is the
    /// Q679 asset baseline the replay rebuilds — then <c>TerrainTexture1</c>
    /// and <c>_3</c>, <c>TerrainPBR2</c>, the region environment with its
    /// three frames and parcel A's environment and <c>MediaID</c> are set, and
    /// <c>region-differ</c> and <c>region-differ-noassets</c> run. The block
    /// is not inside <c>SaveAssets</c>: the noassets save still fetches the
    /// PBR id through the block's own <c>GatherAll</c> (326) and still writes
    /// the dictionary, and the recording carries that ask.
    /// </summary>
    static Dictionary<string, object> RegionAssetCases(
        string scratch, ArchiverModule archiver, Scene scene)
    {
        var assets = new ScriptedAssets();
        scene.RegisterModuleInterface<IAssetService>(assets);
        AssetServiceField.SetValue(scene, assets);
        // The two prim ids Q679 seeded, with the bytes Q679 seeded, so the
        // defaults case's member list is the asset baseline itself.
        assets.Seed(AssetTexture, (sbyte)AssetType.Texture, Encoding.UTF8.GetBytes("texture-bytes"));
        assets.Seed(AssetSound, (sbyte)AssetType.Sound, Encoding.UTF8.GetBytes("sound-bytes"));
        assets.Seed(AssetNormMap, (sbyte)AssetType.Texture, Encoding.UTF8.GetBytes("norm-map-bytes"));
        assets.Seed(AssetSpecMap, (sbyte)AssetType.Texture, Encoding.UTF8.GetBytes("spec-map-bytes"));
        // This row's seeds. Terrain3, the water transparency and every id not
        // listed here is seeded with nothing, so the block's not-found paths
        // are recorded rather than described.
        assets.Seed(Terrain1, (sbyte)AssetType.Texture, Encoding.UTF8.GetBytes("terrain-texture-one"));
        assets.Seed(TerrainPbr2, (sbyte)AssetType.OSMaterial, Encoding.UTF8.GetBytes("terrain-pbr-two"));
        assets.Seed(EnvWaterNormal, (sbyte)AssetType.Texture, Encoding.UTF8.GetBytes("env-water-normal"));
        assets.Seed(EnvZSkyCloud, (sbyte)AssetType.Texture, Encoding.UTF8.GetBytes("env-zsky-cloud"));
        assets.Seed(EnvZSkySun, (sbyte)AssetType.Texture, Encoding.UTF8.GetBytes("env-zsky-sun"));
        assets.Seed(EnvBSkyCloud, (sbyte)AssetType.Texture, Encoding.UTF8.GetBytes("env-bsky-cloud"));
        assets.Seed(ParcelEnvNormal, (sbyte)AssetType.Texture, Encoding.UTF8.GetBytes("env-parcel-normal"));
        assets.Seed(ParcelMedia, (sbyte)AssetType.Texture, Encoding.UTF8.GetBytes("parcel-media"));

        var settingsBefore = TerrainIds(scene);
        int mark = assets.Asked.Count;
        var defaults = RunSave("region-defaults", scratch, archiver, new[] { "save", "oar" });
        defaults["asked"] = assets.Asked.GetRange(mark, assets.Asked.Count - mark);

        // The two environments, through the store's own load path:
        // FromOSDString deserializes the notation and runs FromOSD, answering
        // null for every failure, so a document that does not parse is an
        // error here rather than a scene change that quietly gathers nothing.
        string regionEnvText = RegionEnvironmentDocument();
        string parcelEnvText = ParcelEnvironmentDocument();
        ViewerEnvironment regionEnv = ViewerEnvironment.FromOSDString(regionEnvText);
        ViewerEnvironment parcelEnv = ViewerEnvironment.FromOSDString(parcelEnvText);
        string regionEnvError = regionEnv == null
            ? "FromOSDString answered null for the recorded region environment document"
            : null;
        string parcelEnvError = parcelEnv == null
            ? "FromOSDString answered null for the recorded parcel environment document"
            : null;

        // The direct observation of the ported method: the pin's own
        // GatherAssets over each document, recorded as the dictionary it
        // writes enumerates, apart from the archive the block runs in.
        var regionGathered = regionEnv == null ? null : GatheredIds(regionEnv);
        var parcelGathered = parcelEnv == null ? null : GatheredIds(parcelEnv);

        string changeError = null;
        try
        {
            scene.RegionInfo.RegionSettings.TerrainTexture1 = Terrain1;
            scene.RegionInfo.RegionSettings.TerrainTexture3 = Terrain3;
            scene.RegionInfo.RegionSettings.TerrainPBR2 = TerrainPbr2;
            scene.RegionEnvironment = regionEnv;
            foreach (var lo in scene.LandChannel.AllParcels())
            {
                if (lo.LandData.GlobalID == ParcelA)
                {
                    lo.LandData.Environment = parcelEnv;
                    lo.LandData.MediaID = ParcelMedia;
                }
            }
        }
        catch (Exception error)
        {
            changeError = error.GetType().FullName + ": " + error.Message;
        }
        var settings = TerrainIds(scene);
        var parcelsAfter = new List<Dictionary<string, object>>();
        foreach (var lo in scene.LandChannel.AllParcels())
        {
            parcelsAfter.Add(new Dictionary<string, object>
            {
                ["global_id"] = lo.LandData.GlobalID.ToString(),
                ["environment_set"] = lo.LandData.Environment != null,
                ["media_id"] = lo.LandData.MediaID.ToString(),
            });
        }

        mark = assets.Asked.Count;
        var differ = RunSave("region-differ", scratch, archiver, new[] { "save", "oar" });
        differ["asked"] = assets.Asked.GetRange(mark, assets.Asked.Count - mark);
        mark = assets.Asked.Count;
        var differNoassets = RunSave(
            "region-differ-noassets", scratch, archiver,
            new[] { "save", "oar", "--noassets" });
        differNoassets["asked"] = assets.Asked.GetRange(mark, assets.Asked.Count - mark);
        Progress("region assets");

        return new Dictionary<string, object>
        {
            ["settings_before"] = settingsBefore,
            ["defaults"] = defaults,
            ["settings"] = settings,
            ["region_environment"] = new Dictionary<string, object>
            {
                ["document"] = regionEnvText,
                ["gathered"] = regionGathered,
                ["error"] = regionEnvError,
            },
            ["parcel_environment"] = new Dictionary<string, object>
            {
                ["document"] = parcelEnvText,
                ["gathered"] = parcelGathered,
                ["error"] = parcelEnvError,
                ["global_id"] = ParcelA.ToString(),
                ["media_id"] = ParcelMedia.ToString(),
            },
            ["parcels_after"] = parcelsAfter,
            ["change_error"] = changeError,
            ["seeded"] = new List<Dictionary<string, object>>
            {
                SeededAsset(AssetTexture, AssetType.Texture),
                SeededAsset(AssetSound, AssetType.Sound),
                SeededAsset(AssetNormMap, AssetType.Texture),
                SeededAsset(AssetSpecMap, AssetType.Texture),
                SeededAsset(Terrain1, AssetType.Texture),
                SeededAsset(TerrainPbr2, AssetType.OSMaterial),
                SeededAsset(EnvWaterNormal, AssetType.Texture),
                SeededAsset(EnvZSkyCloud, AssetType.Texture),
                SeededAsset(EnvZSkySun, AssetType.Texture),
                SeededAsset(EnvBSkyCloud, AssetType.Texture),
                SeededAsset(ParcelEnvNormal, AssetType.Texture),
                SeededAsset(ParcelMedia, AssetType.Texture),
            },
            ["differ"] = differ,
            ["differ_noassets"] = differNoassets,
        };
    }

    /// <summary>
    /// The eight terrain ids the block reads off <c>RegionInfo.RegionSettings</c>
    /// (ArchiveWriteRequest.cs 300–324), recorded before and after the change
    /// so the replay takes the block's inputs from the record and the defaults
    /// case is witnessed as defaults rather than assumed.
    /// </summary>
    static Dictionary<string, object> TerrainIds(Scene scene)
    {
        RegionSettings settings = scene.RegionInfo.RegionSettings;
        return new Dictionary<string, object>
        {
            ["terrain_textures"] = new[]
            {
                settings.TerrainTexture1.ToString(),
                settings.TerrainTexture2.ToString(),
                settings.TerrainTexture3.ToString(),
                settings.TerrainTexture4.ToString(),
            },
            ["terrain_pbr"] = new[]
            {
                settings.TerrainPBR1.ToString(),
                settings.TerrainPBR2.ToString(),
                settings.TerrainPBR3.ToString(),
                settings.TerrainPBR4.ToString(),
            },
        };
    }

    /// <summary>
    /// The enumeration order of the dictionary the pin's own
    /// <c>ViewerEnvironment.GatherAssets</c> (ViewerEnvironment.cs 812–815)
    /// writes: the direct observation of the method Q680 ports, each entry the
    /// id and the type <c>Util.AddToGatheredIds</c> (Util.cs 3704–3709) wrote.
    /// </summary>
    static List<Dictionary<string, object>> GatheredIds(ViewerEnvironment environment)
    {
        var uuids = new Dictionary<UUID, sbyte>();
        environment.GatherAssets(uuids);
        var list = new List<Dictionary<string, object>>();
        foreach (KeyValuePair<UUID, sbyte> kvp in uuids)
        {
            list.Add(new Dictionary<string, object>
            {
                ["id"] = kvp.Key.ToString(),
                ["type"] = (int)kvp.Value,
            });
        }
        return list;
    }

    /// <summary>
    /// The region environment document: three frames — sky <c>zsky</c>, water
    /// <c>awater</c>, sky <c>bsky</c> — in this insertion order, which
    /// <c>OSDMap</c>'s dictionary keeps through the notation round trip.
    /// <c>DayCycle.GatherAssets</c> (ViewerDaycycle.cs 377–388) walks
    /// <c>waterframes</c> first and <c>skyframes</c> after, each in its own
    /// dictionary's insertion order, so the ids the block gathers are
    /// awater's, then zsky's, then bsky's — neither the document's order nor
    /// the keys' alphabetical order — and within a frame the ids go in the
    /// field order the pin's <c>GatherAssets</c> writes them (ViewerSky.cs
    /// 454–462, ViewerWater.cs 145–149). The id values are chosen so that
    /// neither order sorts into the other, and a gather that merged through a
    /// sorted collection would record asks and members in an order the pin
    /// never produced.
    /// </summary>
    static string RegionEnvironmentDocument()
    {
        var zSky = new OSDMap
        {
            ["type"] = "sky",
            ["cloud_id"] = EnvZSkyCloud,
            ["halo_id"] = EnvZSkyHalo,
            ["moon_id"] = EnvZSkyMoon,
            ["rainbow_id"] = EnvZSkyRainbow,
            ["sun_id"] = EnvZSkySun,
        };
        var aWater = new OSDMap
        {
            ["type"] = "water",
            ["normal_map"] = EnvWaterNormal,
            ["transparent_texture"] = EnvWaterTransp,
        };
        var bSky = new OSDMap
        {
            ["type"] = "sky",
            ["cloud_id"] = EnvBSkyCloud,
            ["halo_id"] = EnvBSkyHalo,
            ["moon_id"] = EnvBSkyMoon,
            ["rainbow_id"] = EnvBSkyRainbow,
            ["sun_id"] = EnvBSkySun,
        };
        var frames = new OSDMap { ["zsky"] = zSky, ["awater"] = aWater, ["bsky"] = bSky };
        var dayCycle = new OSDMap { ["frames"] = frames, ["name"] = "DayCycle" };
        var document = new OSDMap { ["day_cycle"] = dayCycle };
        return OSDParser.SerializeLLSDNotationFull(document);
    }

    /// <summary>
    /// Parcel A's environment document: one water frame whose
    /// <c>transparent_texture</c> is the zero id written out, so the parcel's
    /// contribution is <c>ParcelEnvNormal</c> alone and the zero skip of
    /// <c>Util.AddToGatheredIds</c> is recorded rather than implied.
    /// </summary>
    static string ParcelEnvironmentDocument()
    {
        var pWater = new OSDMap
        {
            ["type"] = "water",
            ["normal_map"] = ParcelEnvNormal,
            ["transparent_texture"] = UUID.Zero,
        };
        var frames = new OSDMap { ["pwater"] = pWater };
        var dayCycle = new OSDMap { ["frames"] = frames, ["name"] = "DayCycle" };
        var document = new OSDMap { ["day_cycle"] = dayCycle };
        return OSDParser.SerializeLLSDNotationFull(document);
    }

    static Dictionary<string, object> SeededAsset(UUID id, AssetType type) => new()
    {
        ["id"] = id.ToString(),
        ["type"] = (int)type,
    };

    /// <summary>
    /// The legacy materials store on the placed part's <c>DynAttrs</c>: the
    /// namespace <c>OpenSim</c>, the store <c>Materials</c>, and that store's
    /// own <c>Materials</c> key holding the array — the three levels
    /// <c>RecordMaterialsUuids</c> (UuidGatherer.cs 711–727) reads through
    /// <c>DAMap.TryGetStore</c> (DAMap.cs 275–294) and the one
    /// <c>MaterialsModule.GetLegacyStoredMaterialsInPart</c> (MaterialsModule.cs
    /// 282 and 286) uses. The second store, <c>MaterialsDecoy</c>, holds an array
    /// under the same <c>Materials</c> key and an id the pin must not gather, so
    /// a gather that took any <c>Materials</c> array it met rather than the named
    /// store would show an ask and a member the pin never made. The recorded text
    /// is the part's own <c>DAMap.ToXml()</c> — the LLSD the pin stores in the
    /// <c>DynAttrs</c> column and writes into the archive's <c>objects/</c>
    /// member (SceneObjectSerializer.cs 1742–1745) — so the replay reads the
    /// pin's document through the parser the column and the OAR object reader
    /// use, and not through a shape the test built.
    /// </summary>
    static string SeedLegacyMaterials(SceneObjectGroup group)
    {
        var material = new OSDMap
        {
            ["NormMap"] = AssetNormMap,
            ["SpecMap"] = AssetSpecMap,
        };
        var store = new OSDMap
        {
            ["Materials"] = new OSDArray { new OSDMap { ["Material"] = material } },
        };
        var decoy = new OSDMap
        {
            ["Materials"] = new OSDArray
            {
                new OSDMap
                {
                    ["Material"] = new OSDMap { ["NormMap"] = AssetDecoyMaterials },
                },
            },
        };
        group.RootPart.DynAttrs ??= new DAMap();
        group.RootPart.DynAttrs.SetStore("OpenSim", "Materials", store);
        group.RootPart.DynAttrs.SetStore("OpenSim", "MaterialsDecoy", decoy);
        return group.RootPart.DynAttrs.ToXml();
    }

    static Dictionary<string, object> Seeded(
        SceneObjectGroup group, UUID texture, UUID sound, UUID collisionSound,
        string dynAttrsXml = null) => new()
    {
        ["name"] = group.Name,
        ["id"] = group.UUID.ToString(),
        // The position the `objects/` member name carries, in the prim
        // record's own spelling, so the Rust replay rebuilds the same names.
        ["position"] = new[]
        {
            (double)group.AbsolutePosition.X,
            (double)group.AbsolutePosition.Y,
            (double)group.AbsolutePosition.Z,
        },
        ["texture"] = texture.ToString(),
        ["sound"] = sound.ToString(),
        ["collision_sound"] = collisionSound.ToString(),
        // The part's own DynAttrs document, or null where it carries none. The
        // gatherer reads the legacy materials out of it, so the replay parses
        // this text rather than rebuilding the shape.
        ["dyn_attrs_xml"] = dynAttrsXml,
    };

    /// <summary>
    /// An <c>IAssetService</c> that answers the ids it is seeded with and nothing
    /// else. <c>ArchiveWriteRequest.Save</c> takes <c>m_rootScene.AssetService</c>
    /// (193) and <c>UuidGatherer.GetAsset</c> is
    /// <c>m_assetService.Get(uuid.ToString())</c> (777), so this is the whole of
    /// what the save can reach. Every call is recorded, because the order the
    /// gatherer asks in is part of what the row claims.
    /// </summary>
    sealed class ScriptedAssets : IAssetService
    {
        public readonly List<string> Asked = new();
        readonly Dictionary<UUID, AssetBase> answered = new();

        public void Seed(UUID id, sbyte type, byte[] data) =>
            answered[id] = new AssetBase(id, "seeded", type, UUID.Zero.ToString()) { Data = data };

        public AssetBase Get(string id)
        {
            Asked.Add(id);
            return UUID.TryParse(id, out UUID parsed) && answered.TryGetValue(parsed, out AssetBase asset)
                ? asset
                : null;
        }

        public AssetBase Get(string id, string foreignAssetService, bool storeOnLocalGrid)
            => Get(id);

        public AssetMetadata GetMetadata(string id) => null;

        public byte[] GetData(string id) => Get(id)?.Data;

        public AssetBase GetCached(string id) => Get(id);

        public bool Get(string id, object sender, AssetRetrieved handler) => false;

        public void Get(string id, string foreignAssetService, bool storeOnLocalGrid,
            SimpleAssetRetrieved callBack)
        {
        }

        public bool[] AssetsExist(string[] ids)
        {
            var answer = new bool[ids.Length];
            for (int i = 0; i < ids.Length; i++)
                answer[i] = UUID.TryParse(ids[i], out UUID parsed) && answered.ContainsKey(parsed);
            return answer;
        }

        public string Store(AssetBase asset) => asset?.FullID.ToString();

        public bool UpdateContent(string id, byte[] data) => false;

        public bool Delete(string id) => false;
    }

}

// Only the membership input is supplied; an unexpected call fails the run.
// Copied from tools/permissions-oracle/Program.cs, which the permission
// recording's groups proxy follows.
public class InputProxy : DispatchProxy
{
    Func<string, object[], object> read;
    public static T For<T>(Func<string, object[], object> read) where T : class
    {
        T proxy = Create<T, InputProxy>();
        ((InputProxy)(object)proxy).read = read;
        return proxy;
    }
    protected override object Invoke(MethodInfo method, object[] args) => read(method.Name, args);
}