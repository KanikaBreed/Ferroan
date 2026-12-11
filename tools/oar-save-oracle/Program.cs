// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// The Q676 observation: what Pin10 `save oar` writes, and what it calls the
// members it writes.
//
// Four groups of cases. The `saves` group calls
// ArchiverModule.HandleSaveOarConsoleCommand on an in-process scene and reads
// the archive back with the pinned TarArchiveReader, so the member paths and
// their order are the writer's own and not a re-derivation of them. The
// `grammar` group runs the console forms the seven recorded lines never use —
// the `--` pieces, the `+` and `-` suffixes, the bundles and inline values of
// the two short options that take a value, and the unregistered forms —
// through the handler's own `NDesk.Options` registrations copied verbatim and
// through the handler itself, and records what each of the two runs answered.
// The `controls` group calls ArchiveWriteRequest.CreateControlFile over scenes
// the program places on the grid, with the `datetime` element replaced by a
// fixed stamp. The `names` group calls the pinned ArchiveConstants naming
// functions over fixed ids, names and positions.
//
// A member's body is not recorded. Its bytes belong to the row that writes it
// (P5.64 landdata, P5.65 assets and objects, P5.66 settings and terrain), and a
// size here would go red on a change those rows own. What is recorded is the
// layout: which members exist, in what order, with which type flag, and the
// control file's own text.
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

    /// <summary>The five files the recorded values came from.</summary>
    static readonly string[] Sources =
    {
        "Source/OpenSim.Region.CoreModules/World/Archiver/ArchiverModule.cs",
        "Source/OpenSim.Region.CoreModules/World/Archiver/ArchiveWriteRequest.cs",
        "Source/OpenSim.Region.CoreModules/World/Archiver/ArchiveScenesGroup.cs",
        "Source/OpenSim.Framework.Serialization/ArchiveConstants.cs",
        "Source/OpenSim.Framework.Serialization/TarArchiveReader.cs",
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
            + "bodies, filters, perms and tall recorded, "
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
        }
        catch (Exception error)
        {
            record["error"] = error.GetType().FullName + ": " + error.Message;
        }
        return record;
    }

    // --------------------------------------------------------------- controls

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