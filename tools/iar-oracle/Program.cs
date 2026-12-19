// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// The IAR oracle records what the pinned InventoryArchiverModule does with
// `load iar`, case by case, into fixtures/iar/load.json.
//
// Every case runs two observations of one archive. Part A runs the whole
// console command through the module's handler against a real scene: the log
// lines, the OptionException when the line does not parse, the loaded event's
// succeeded flag, load count and exception message, and the canonical tree
// dump of the case user's inventory. Part B runs InventoryArchiveReadRequest
// directly over the same bytes against recording stubs: the AddFolder and
// AddItem arguments in call order, the notices, the returned loaded nodes and
// the asset stores. A store row is recorded for an `_object.xml` member and
// for no other: the pin's `LoadAsset` stores every asset that passes the
// analysis (564), while this port keeps only the member it rewrote, so the
// cases whose archives carry a non-object member leave Part B off (Q686's
// recorded boundary, `tools/iar-oracle/README.md`).
//
// The ids the load mints are random, so the fixture folds them: a seeded id
// (an account or a seed folder) stays literal and a minted id reads
// <uuid:N> in first-appearance order, on both sides. A link item's asset id
// is the remapped target id the load minted, so it folds too. An item whose
// creation date came from the clock reads "<now>". A case marked "prefix"
// compares its logs with the failed-summary line dropped from both sides: the
// pull parser's position-dependent text (a truncated or malformed document's
// line and column) is not reproducible from a tree parse, and the event
// still pins the succeeded flag and the exception's presence.
//
// Q683 adds three recorded sections beside the cases, all from the pinned
// code and the pinned dependency assemblies:
//
//   sources  ArchiveHelpers.GetStream over the load-path shapes: the
//            File.Exists win, the Uri parse's accept and refuse, the file
//            scheme's AbsolutePath target, and the http/https fetch through
//            an in-process HttpListener (status, declared-zero, redirect,
//            userinfo, transport failure) with what the server saw.
//   items    the real EventQueueGetModule.SendBulkUpdateInventoryItem event
//            bytes for crafted items — the LLSDxmlEncode2 shapes, the
//            osUTF8 255-byte truncation and the 0x7ffffff CRC mask the pin
//            uses on this path.
//   packets  the LLClientView bulk-update folder walk (SendBulkUpdateInventory
//            Folder, 2692-2780) over a seeded tree, transcribed from those
//            lines, with each BulkUpdateInventoryPacket serialized by the
//            pinned OpenMetaverse packet class (ToBytes).
//
// The load cases gain two fields: `escaped` (the exception that left the
// handler when the load path resolution refused — only InventoryArchiver
// Exception is caught, InventoryArchiverModule.cs 423) and `push` (the
// SendBulkUpdateInventory calls UpdateClientWithLoadedNodes made to a
// present owner's client, in node order). The scratch directory and the
// listener's host and port fold to {scratch} and {http-host} on every
// string.
//
// Usage: IarOracle <generate|verify> <fixture-dir> --revision <sha>

using System.Globalization;
using System.IO.Compression;
using System.Net;
using System.Net.Sockets;
using System.Reflection;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using System.Xml.Linq;
using Microsoft.Extensions.Logging;
using NDesk.Options;
using Nini.Config;
using OpenMetaverse;
using OpenMetaverse.Packets;
using OpenSim.Framework;
using OpenSim.Framework.Serialization;
using OpenSim.Region.ClientStack.LindenCaps;
using OpenSim.Region.CoreModules.Avatar.Inventory.Archiver;
using OpenSim.Region.CoreModules.World.Archiver;
using OpenSim.Region.Framework.Scenes;
using OpenSim.Region.Framework.Scenes.Serialization;
using OpenSim.Services.Interfaces;
using OpenSim.Tests.Common;

if (args.Length != 4 || args[2] != "--revision")
{
    Console.Error.WriteLine("usage: IarOracle <generate|verify> <fixture-dir> --revision <sha>");
    return 2;
}

string action = args[0];
string fixtureDir = args[1];
string revision = args[3];
if (action != "generate" && action != "verify")
{
    Console.Error.WriteLine("action must be generate or verify");
    return 2;
}

var enUs = CultureInfo.GetCultureInfo("en-US");
CultureInfo.CurrentCulture = enUs;
CultureInfo.CurrentUICulture = enUs;
CultureInfo.DefaultThreadCurrentCulture = enUs;
CultureInfo.DefaultThreadCurrentUICulture = enUs;

// SceneHelpers loads service plugins by a relative filename, so the working
// directory has to be the one that holds those assemblies while the scene
// starts; the console command then resolves the archive name against a
// scratch directory of its own.
Directory.SetCurrentDirectory(AppContext.BaseDirectory);

string scratch = Path.Combine(Path.GetTempPath(), "ferroan-iar-oracle");
Directory.CreateDirectory(scratch);
foreach (string leftover in Directory.GetFiles(scratch))
    File.Delete(leftover);

var oracle = new Oracle(scratch);
var document = oracle.Run(revision);

string text = document.ToJsonString(new JsonSerializerOptions { WriteIndented = true });
string digest = Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(text))).ToLowerInvariant();
int caseCount = document["cases"]?.AsArray().Count ?? 0;

Directory.CreateDirectory(fixtureDir);
string jsonPath = Path.Combine(fixtureDir, "load.json");
string digestPath = Path.Combine(fixtureDir, "digest.txt");
if (action == "generate")
{
    var utf8 = new UTF8Encoding(encoderShouldEmitUTF8Identifier: false);
    File.WriteAllText(jsonPath, text, utf8);
    File.WriteAllText(digestPath, digest + "\n", utf8);
    Console.WriteLine($"iar load: {caseCount} cases {digest}");
    return 0;
}

string gotText = File.ReadAllText(jsonPath);
string gotDigest = File.ReadAllText(digestPath).Trim();
if (gotText == text && gotDigest == digest)
{
    Console.WriteLine($"iar load: {caseCount} cases {digest}");
    return 0;
}

Console.Error.WriteLine("iar load fixture mismatch");
Console.Error.WriteLine($"digest file {gotDigest}");
Console.Error.WriteLine($"digest run  {digest}");
if (gotText != text)
{
    string[] gotLines = gotText.Split('\n');
    string[] wantLines = text.Split('\n');
    int shared = Math.Min(gotLines.Length, wantLines.Length);
    for (int line = 0; line < shared; line++)
    {
        if (gotLines[line] != wantLines[line])
        {
            Console.Error.WriteLine($"first difference at line {line + 1}:");
            Console.Error.WriteLine($"  file  {gotLines[line]}");
            Console.Error.WriteLine($"  run   {wantLines[line]}");
            break;
        }
    }
    Console.Error.WriteLine($"line counts: file {gotLines.Length}, run {wantLines.Length}");
}
return 1;

/// One seeded account: the fixed id, the name the command resolves and the
/// raw password `SetPassword` stores.
sealed class AccountSpec
{
    public required UUID Id;
    public required string First;
    public required string Last;
    public required string Password;
}

/// One seeded folder, written through the service so the checks run. A root
/// folder seeds as type None, not Root: `AddFolder` refuses any folder whose
/// type is not None while the owner has no root folder yet, and the load finds
/// the root by the name "My Inventory", never by its type. The child type the
/// load assigns comes from the resolved parent's type, so a None root behaves
/// exactly as a Root one.
sealed class FolderSpec
{
    public required UUID Id;
    public required UUID Owner;
    public required string Name;
    public short Type = -1;
    public UUID Parent = UUID.Zero;
    public ushort Version = 1;
}

/// One seeded item, for the realistic save cases. The creation date is a
/// fixed constant so the saved archive is byte-identical between runs.
sealed class SeedItemSpec
{
    public required UUID Id;
    public required UUID Folder;
    public required UUID Owner;
    public required string Name;
    public UUID AssetId = UUID.Zero;
    public int AssetType = 1;
    public int InvType = 1;
    public string CreatorId = "";
    public string CreatorData = "";
    public string Description = "";
    public uint BasePermissions;
    public uint CurrentPermissions;
    public uint EveryOnePermissions;
    public uint NextPermissions;
    public byte SaleType;
    public int SalePrice;
    public uint Flags;
    public UUID GroupId = UUID.Zero;
    public bool GroupOwned;
    public int CreationDate = 1700000000;
}

/// One fixture case: the seed, the archive and the command line, plus which
/// observations run.
sealed class CaseSpec
{
    public required string Name;
    public string Compare = "full";
    /// The account whose tree the dump reads and Part B loads for.
    public required UUID User;
    public required List<AccountSpec> Accounts;
    public List<FolderSpec> Folders = new();
    public List<SeedItemSpec> Items = new();
    /// The full argv, "load" and "iar" included.
    public required string[] Command;
    public string InvPath = "";
    public bool Merge;
    /// Unrecorded runs before the recorded one, for the merge-after case.
    public List<string[]> PreRuns = new();
    public required Func<Oracle, CaseSpec, byte[]> BuildArchive;
    public bool PartA = true;
    public bool PartB = true;
    public List<string> RefuseItems = new();
    /// Q683: the load path the command line carries. Null keeps
    /// `Command`'s own seventh argument; a template builds it at run time
    /// (the scratch directory and the listener origin are not fixed text).
    public Func<Oracle, string> LoadPath = null;
    /// Q683: the owner's presence for the run. "none" creates no presence
    /// (every case but the two push cases); "plain" creates one with
    /// `IsChildAgent` false, so the loaded nodes reach its client; "child"
    /// creates one that stays a child agent, so nothing reaches it.
    public string Presence = "none";
}

/// The fixed-id helpers: every id the oracle chooses derives from the case
/// index and a slot, so a run is reproducible and the ids never collide
/// between cases.
static class Ids
{
    public static UUID Account(int n, int slot = 0) =>
        new($"00000000-0000-4000-8000-{n:x8}{slot:x4}");
    public static UUID Folder(int n, int slot) =>
        new($"00000000-0000-4000-8001-{n:x8}{slot:x4}");
    public static UUID OldItem(int n, int slot) =>
        new($"33333333-4444-4555-8666-{n:x8}{slot:x4}");
    public static UUID Asset(int n, int slot) =>
        new($"44444444-4444-4444-8444-{n:x8}{slot:x4}");
    /// The folder id an archive's member path carries: the source archive's
    /// own ids, which the load never copies.
    public static UUID SourceFolder(int n, int slot) =>
        new($"55555555-6666-4777-8888-{n:x8}{slot:x4}");
}

sealed class Oracle
{
    public const string ArchiveName = "archive.iar";

    readonly string scratch;
    readonly Scene scene;
    readonly LogRecorder logs = new();
    /// Q683: the in-process HTTP server the `http`/`https` load paths and the
    /// recorded sources fetch from. One instance serves every case.
    readonly HttpFixture http = new();

    public IarModule Module { get; }
    EventRecord lastEvent;
    /// Q683: the exception that left the handler on the recorded run, when
    /// one did. `RunHandler` clears it before every run.
    Exception escaped;

    /// The scratch directory the load cases resolve relative paths against.
    public string ScratchDir => scratch;

    /// The listener's origin, e.g. `http://127.0.0.1:34567`.
    public string Origin => http.Origin;

    /// The listener's host and port alone, for a URI that carries its own scheme.
    public string HostPort => http.HostPort;

    public Oracle(string scratch)
    {
        this.scratch = scratch;
        LoggerProvider.LoggerFactory = logs;
        var config = new IniConfigSource();
        config.AddConfig("Modules");
        config.Configs["Modules"].Set("UserManagementModule", "BasicUserManagementModule");
        var helpers = new SceneHelpers();
        scene = helpers.SetupScene("IarLoad", UUID.Random(), 256, 256, config);
        Module = new IarModule();
        SceneHelpers.SetupSceneModules(scene, config, Module);
        scene.SetModuleInterfaces();
        Module.OnInventoryArchiveLoaded += RecordEvent;
        Directory.SetCurrentDirectory(this.scratch);
    }

    void RecordEvent(UUID id, bool succeeded, UserAccount userInfo, string invPath,
        Stream loadStream, Exception reportedException, int loadCount) =>
        lastEvent = new EventRecord
        {
            Succeeded = succeeded,
            LoadCount = loadCount,
            Exception = reportedException?.Message,
        };

    public JsonObject Run(string revision)
    {
        var document = new JsonObject { ["revision"] = revision };
        var cases = new JsonArray();
        foreach (CaseSpec spec in CaseList.Cases())
        {
            // A case that never prints its done line is the one still running;
            // a hung oracle is otherwise silent until the digest.
            Console.Error.WriteLine($"iar oracle: {spec.Name}");
            cases.Add(RunCase(spec));
            Console.Error.WriteLine($"iar oracle: {spec.Name} done");
        }
        document["cases"] = cases;
        Console.Error.WriteLine("iar oracle: sources");
        document["sources"] = RunSources();
        Console.Error.WriteLine("iar oracle: sources done");
        Console.Error.WriteLine("iar oracle: items");
        document["items"] = RunItems();
        Console.Error.WriteLine("iar oracle: items done");
        Console.Error.WriteLine("iar oracle: packets");
        document["packets"] = RunPackets();
        Console.Error.WriteLine("iar oracle: packets done");
        // The scratch directory and the listener's port are machine state;
        // every string in the document carries them folded, on both sides.
        FoldVolatile(document);
        http.Dispose();
        return document;
    }

    JsonObject RunCase(CaseSpec spec)
    {
        foreach (AccountSpec account in spec.Accounts)
        {
            var ua = new UserAccount(account.Id) { FirstName = account.First, LastName = account.Last };
            ua.ServiceURLs = new Dictionary<string, object>();
            scene.UserAccountService.StoreUserAccount(ua);
            scene.AuthenticationService.SetPassword(account.Id, account.Password);
        }
        foreach (FolderSpec folder in spec.Folders)
        {
            if (!scene.InventoryService.AddFolder(ToFolder(folder)))
                throw new InvalidOperationException($"{spec.Name}: seeding folder {folder.Name} was refused");
        }
        foreach (SeedItemSpec item in spec.Items)
        {
            if (!scene.InventoryService.AddItem(ToItem(item)))
                throw new InvalidOperationException($"{spec.Name}: seeding item {item.Name} was refused");
        }

        byte[] archive = spec.BuildArchive(this, spec);
        // Q683: the `/case` route serves this case's archive bytes, so an
        // `http` load path fetches exactly the bytes the file paths read.
        http.Payload = archive;

        string[] command = spec.Command;
        if (spec.LoadPath != null)
        {
            // The load-path template builds the seventh argument at run
            // time: the scratch directory and the port are not fixed text.
            command = (string[])spec.Command.Clone();
            command[6] = spec.LoadPath(this);
        }

        AccountSpec user = spec.Accounts.First(a => a.Id == spec.User);
        var json = new JsonObject
        {
            ["name"] = spec.Name,
            ["compare"] = spec.Compare,
            ["command"] = ArrayNode(command),
            ["merge"] = spec.Merge,
            ["inv_path"] = spec.InvPath,
            ["archive"] = Convert.ToBase64String(archive),
            ["user"] = new JsonObject { ["first"] = user.First, ["last"] = user.Last },
            ["pre_runs"] = new JsonArray(spec.PreRuns.Select(ArrayNode).ToArray()),
            ["seed"] = SeedNode(spec, user),
            // Q683: the presence the run seated, so the replay knows whether
            // the push rows must match the loaded nodes or stay empty.
            ["presence"] = spec.Presence,
        };
        json["part_a"] = spec.PartA ? RunPartA(spec, archive, command) : null;
        json["part_b"] = spec.PartB ? RunPartB(spec, archive) : null;
        return json;
    }

    JsonObject SeedNode(CaseSpec spec, AccountSpec user)
    {
        var accounts = new JsonArray();
        foreach (AccountSpec account in spec.Accounts)
        {
            accounts.Add(new JsonObject
            {
                ["id"] = account.Id.ToString(),
                ["first"] = account.First,
                ["last"] = account.Last,
                ["password"] = account.Password,
            });
        }
        var folders = new JsonArray();
        foreach (FolderSpec folder in spec.Folders)
        {
            folders.Add(new JsonObject
            {
                ["id"] = folder.Id.ToString(),
                ["owner"] = folder.Owner.ToString(),
                ["name"] = folder.Name,
                ["type"] = folder.Type,
                ["parent"] = folder.Parent.ToString(),
                ["version"] = folder.Version,
            });
        }
        return new JsonObject { ["accounts"] = accounts, ["folders"] = folders };
    }

    JsonObject RunPartA(CaseSpec spec, byte[] archive, string[] command)
    {
        File.WriteAllBytes(Path.Combine(scratch, ArchiveName), archive);

        // Q683: the presence the run sees, when the case asks for one. The
        // pushed-node recording fills during the recorded run below; the
        // pre-runs push into the same list and are dropped with it.
        List<string[]> pushed = CreatePresence(spec);

        long start = NowSeconds();
        foreach (string[] preRun in spec.PreRuns)
        {
            logs.Clear();
            lastEvent = null;
            RunHandler(preRun);
        }
        logs.Clear();
        lastEvent = null;
        escaped = null;
        pushed?.Clear();
        string optionException = RunHandler(command);
        long end = NowSeconds();

        var part = new JsonObject { ["logs"] = logs.JsonRows() };
        part["option_exception"] = optionException == null ? null : JsonValue.Create(optionException);
        // Q683: the load-path resolution's exception, when one left the
        // handler. The pin catches only InventoryArchiverException there.
        part["escaped"] = escaped == null
            ? null
            : new JsonObject
            {
                ["type"] = escaped.GetType().FullName,
                ["message"] = escaped.Message,
            };
        part["event"] = lastEvent == null
            ? null
            : new JsonObject
            {
                ["succeeded"] = lastEvent.Succeeded,
                ["load_count"] = lastEvent.LoadCount,
                ["exception"] = lastEvent.Exception == null ? null : JsonValue.Create(lastEvent.Exception),
            };

        InventoryFolderBase root = scene.InventoryService.GetRootFolder(spec.User);
        if (root == null)
            throw new InvalidOperationException($"{spec.Name}: the dump user has no root folder");
        // One tokenizer for the whole part: the pushed ids fold first, in
        // push order, and the tree dump continues the same numbering, so a
        // node reads the same token in both.
        var tokenizer = new Tokenizer(SeedIds(spec));
        var pushRows = new JsonArray();
        if (pushed != null)
        {
            foreach (string[] entry in pushed)
            {
                pushRows.Add(new JsonObject
                {
                    ["kind"] = entry[0],
                    ["id"] = tokenizer.Fold(entry[1]),
                    ["name"] = entry[2],
                });
            }
        }
        part["push"] = pushRows;
        var rows = new JsonArray();
        DumpFolder(root, rows, start, end);
        foreach (JsonNode row in rows)
            FoldRow((JsonObject)row, tokenizer);
        part["tree"] = rows;
        return part;
    }

    /// Q683: the owner's presence for one run, and the list its client's
    /// `SendBulkUpdateInventory` calls fill. `null` for a case with no
    /// presence: every case but the two push cases records an empty push
    /// array, which is the absent-owner observation.
    List<string[]> CreatePresence(CaseSpec spec)
    {
        if (spec.Presence == "none")
            return null;
        if (spec.Presence != "plain" && spec.Presence != "child")
            throw new InvalidOperationException($"{spec.Name}: unknown presence {spec.Presence}");
        ScenePresence presence = null;
        var pushed = new List<string[]>();
        UUID user = spec.User;
        var client = InputProxy.For<IClientAPI>((m, a) => m switch
        {
            "get_AgentId" => user,
            "get_SceneAgent" => presence,
            "get_FirstName" => "Percy",
            "get_LastName" => "Shelley",
            "get_Name" => "Percy Shelley",
            "get_StartPos" => new Vector3(96f, 96f, 20f),
            "get_StartFar" => 128f,
            "RefreshGroupMembership" => null,
            "IsGroupMember" => false,
            "GetGroupPowers" => 0ul,
            "SendBulkUpdateInventory" => RecordPush(pushed, (InventoryNodeBase)a[0]),
            // The presence constructor subscribes to the client's events.
            _ when m.StartsWith("add_", StringComparison.Ordinal) => null,
            _ => throw new NotSupportedException($"the client stub was asked for {m}"),
        });
        // The graph's normal presence registration is protected internal in
        // the pin, and a new presence is always seated a child; the case's
        // setting moves it out of that seat afterwards.
        var add = typeof(SceneGraph).GetMethod(
            "CreateAndAddChildScenePresence", BindingFlags.Instance | BindingFlags.NonPublic);
        // The presence's animator pulls `DefaultAvatarAnimations`'s static
        // initializer, which reads `data/avataranimations.xml` relative to
        // the working directory; the build's base directory carries the file
        // with the output. The load's own runs resolve against the scratch
        // directory, so the working directory goes back after the seat.
        string previous = Directory.GetCurrentDirectory();
        Directory.SetCurrentDirectory(AppContext.BaseDirectory);
        try
        {
            presence = (ScenePresence)add.Invoke(
                scene.SceneGraph, [client, new AvatarAppearance(), PresenceType.User]);
        }
        finally
        {
            Directory.SetCurrentDirectory(previous);
        }
        presence.IsChildAgent = spec.Presence == "child";
        return pushed;
    }

    static object RecordPush(List<string[]> pushed, InventoryNodeBase node)
    {
        pushed.Add([node is InventoryFolderBase ? "folder" : "item", node.ID.ToString(), node.Name]);
        return null;
    }

    string RunHandler(string[] argv)
    {
        try
        {
            Module.RunLoadInv("load iar", argv);
            return null;
        }
        catch (OptionException e)
        {
            return e.Message;
        }
        catch (Exception e)
        {
            // Q683: a load-path resolution failure is no InventoryArchiver
            // Exception, so it leaves the handler the way the pin's does.
            escaped = e;
            return null;
        }
    }

    JsonObject RunPartB(CaseSpec spec, byte[] archive)
    {
        logs.Clear();
        long start = NowSeconds();
        var state = new PartBState { Refuse = new HashSet<string>(spec.RefuseItems) };
        foreach (FolderSpec folder in spec.Folders)
            state.Seed.Add(ToFolder(folder));
        var accounts = spec.Accounts
            .Select(a => new UserAccount(a.Id) { FirstName = a.First, LastName = a.Last })
            .ToList();
        UserAccount user = accounts.First(a => a.PrincipalID == spec.User);

        IInventoryService inventory = InputProxy.For<IInventoryService>((method, args) => InventoryCall(method, args, state));
        IAssetService assets = InputProxy.For<IAssetService>((method, args) => AssetCall(method, args, state));
        IUserAccountService uacc = InputProxy.For<IUserAccountService>((method, args) => AccountCall(method, args, accounts));

        using var gz = new GZipStream(new MemoryStream(archive), CompressionMode.Decompress);
        var request = new InventoryArchiveReadRequest(
            UUID.Zero, null, inventory, assets, uacc, user, spec.InvPath, gz, spec.Merge);
        Dictionary<UUID, InventoryNodeBase> loaded = request.Execute();
        long end = NowSeconds();

        var tokenizer = new Tokenizer(SeedIds(spec));
        var part = new JsonObject();
        var calls = new JsonArray();
        foreach (object call in state.Calls)
        {
            JsonObject row = call switch
            {
                FolderCall folderCall => FolderRow(folderCall.Folder),
                ItemCall itemCall => ItemRow(itemCall.Item, start, end),
                _ => throw new InvalidOperationException($"unknown call record {call}"),
            };
            FoldRow(row, tokenizer);
            calls.Add(row);
        }
        part["calls"] = calls;
        part["logs"] = logs.JsonRows();
        var loadedRows = new JsonArray();
        foreach (KeyValuePair<UUID, InventoryNodeBase> pair in loaded)
        {
            loadedRows.Add(new JsonObject
            {
                ["id"] = tokenizer.Fold(pair.Key.ToString()),
                ["kind"] = pair.Value is InventoryFolderBase ? "folder" : "item",
                ["name"] = pair.Value is InventoryFolderBase folder
                    ? folder.Name
                    : ((InventoryItemBase)pair.Value).Name,
            });
        }
        part["loaded"] = loadedRows;
        var stores = new JsonArray();
        foreach (JsonObject store in state.Stores)
            stores.Add(store);
        part["stores"] = stores;
        var refuse = new JsonArray();
        foreach (string name in spec.RefuseItems)
            refuse.Add(name);
        part["refuse_items"] = refuse;
        return part;
    }

    // ---- the Q683 sections ----

    /// The load-path shapes `ArchiveHelpers.GetStream` resolves, recorded
    /// with what the stream was, what it carried and what an `http` server
    /// saw. The pin's own `GetStream` runs; nothing here transcribes it.
    JsonArray RunSources()
    {
        File.WriteAllText(Path.Combine(scratch, "source-existing.iar"), "existing source bytes\n");
        File.WriteAllText(Path.Combine(scratch, "a%20b.iar"), "escaped name bytes\n");
        File.WriteAllText(Path.Combine(scratch, "http:colon"), "colon name bytes\n");
        http.Payload = Encoding.UTF8.GetBytes("source fetch bytes\n");
        var rows = new JsonArray();
        foreach ((string name, Func<Oracle, string> path) in SourceList.Cases())
        {
            http.ClearSeen();
            string resolved = path(this);
            var row = new JsonObject { ["name"] = name, ["path"] = resolved };
            try
            {
                using Stream stream = ArchiveHelpers.GetStream(resolved);
                row["kind"] = stream.GetType().Name;
                if (stream is FileStream file)
                    row["target"] = file.Name;
                using var memory = new MemoryStream();
                stream.CopyTo(memory);
                row["content"] = Convert.ToBase64String(memory.ToArray());
            }
            catch (Exception e)
            {
                row["kind"] = "error";
                row["error_type"] = e.GetType().FullName;
                row["error_message"] = e.Message;
            }
            var server = new JsonArray();
            foreach (string seen in http.Snapshot())
                server.Add(JsonValue.Create(seen));
            row["server"] = server;
            rows.Add(row);
        }
        return rows;
    }

    /// The bulk-update item events: the real `EventQueueGetModule` builds
    /// each one with the pinned `LLSDxmlEncode2`, `osUTF8` and the
    /// `0x7ffffff`-masked CRC, and the module's own queue carries the bytes
    /// out untouched.
    JsonArray RunItems()
    {
        UUID avatar = new("77777777-8888-4999-9aaa-000000000001");
        var tryGet = typeof(EventQueueGetModule).GetMethod(
            "TryGetQueue", BindingFlags.Instance | BindingFlags.NonPublic);
        var rows = new JsonArray();
        foreach (ItemCase itemCase in ItemList.Cases())
        {
            InventoryItemBase item = itemCase.Build();
            var module = new EventQueueGetModule();
            Queue<byte[]> queue = (Queue<byte[]>)tryGet.Invoke(module, [avatar]);
            queue.Clear();
            module.SendBulkUpdateInventoryItem(item, avatar, itemCase.Transaction);
            if (queue.Count != 1)
                throw new InvalidOperationException(
                    $"item {itemCase.Name}: the module enqueued {queue.Count} events, wanted 1");
            byte[] eventBytes = queue.Dequeue();
            rows.Add(new JsonObject
            {
                ["name"] = itemCase.Name,
                ["avatar"] = avatar.ToString(),
                ["transaction"] = itemCase.Transaction.ToString(),
                ["item"] = EventItemFields(item),
                ["event"] = Convert.ToBase64String(eventBytes),
            });
        }
        return rows;
    }

    /// The item's fields as the event reads them, recorded beside the bytes
    /// so a diff names the field that moved.
    static JsonObject EventItemFields(InventoryItemBase item) => new()
    {
        ["item_id"] = item.ID.ToString(),
        ["asset_id"] = item.AssetID.ToString(),
        ["creator_id"] = item.CreatorIdAsUuid.ToString(),
        ["folder"] = item.Folder.ToString(),
        ["owner"] = item.Owner.ToString(),
        ["group_id"] = item.GroupID.ToString(),
        ["group_owned"] = item.GroupOwned,
        ["name"] = item.Name,
        ["description"] = item.Description,
        ["inv_type"] = item.InvType,
        ["asset_type"] = item.AssetType,
        ["sale_type"] = item.SaleType,
        ["sale_price"] = item.SalePrice,
        ["base_permissions"] = item.BasePermissions,
        ["current_permissions"] = item.CurrentPermissions,
        ["everyone_permissions"] = item.EveryOnePermissions,
        ["next_permissions"] = item.NextPermissions,
        ["group_permissions"] = item.GroupPermissions,
        ["flags"] = item.Flags,
        ["creation_date"] = item.CreationDate,
        ["experience_id"] = item.ExperienceID.ToString(),
    };

    /// The folder walk: the pin's `SendBulkUpdateInventoryFolder` and
    /// `SendBulkUpdateInventoryFolderRecursive` (LLClientView.cs 2692-2780)
    /// transcribed line for line over the real inventory service, each
    /// packet serialized by the pinned OpenMetaverse `BulkUpdateInventoryPacket`.
    JsonArray RunPackets()
    {
        UUID walker = Ids.Account(900);
        UUID rootId = Ids.Folder(900, 0);
        UUID lootId = Ids.Folder(900, 1);
        UUID deepId = Ids.Folder(900, 2);
        UUID emptyId = Ids.Folder(900, 3);
        AddSeedFolder(rootId, walker, "My Inventory", UUID.Zero);
        AddSeedFolder(lootId, walker, "Loot", rootId);
        AddSeedFolder(deepId, walker, "Deep", lootId);
        AddSeedFolder(emptyId, walker, "Empty", rootId);
        // Seven items in Loot: the walk sends five per packet from the end
        // of the list and the last packet carries the remaining two. One of
        // them is longer than the 255-byte name field, one carries the
        // characters the LLSD writer escapes, and Deep's two sit under a
        // folder the items packet has already flushed. Every item also
        // carries a distinct value in each field the block reads — the
        // masks, two flags sets inside and one outside the wire mask, a
        // sale, a group, the sbyte-cast pair and distinct creator, asset
        // and creation date — so a swapped or dropped mapping cannot hide
        // behind an equal default, and the stored item each block was
        // built from is recorded beside the blocks in "inputs".
        for (int slot = 0; slot < 7; slot++)
        {
            string name = slot switch
            {
                6 => new string('x', 300),
                5 => "A & B <C> \"D\" 'E'",
                _ => $"LootItem{slot}",
            };
            int s = slot;
            AddSeedItem(Ids.OldItem(900, s), walker, lootId, name,
                s == 5 ? "the <desc> & \"quotes\"" : $"desc {s}",
                item =>
                {
                    item.AssetID = Ids.Asset(900, s);
                    item.CreatorId = Ids.Account(910 + s).ToString();
                    item.BasePermissions = 0x1000000u + (uint)s;
                    item.CurrentPermissions = 0x2000000u + (uint)(s * 0x11111);
                    item.EveryOnePermissions = 0x3000000u + (uint)s;
                    item.NextPermissions = 0x4000000u + (uint)(s * 0x3333);
                    item.GroupPermissions = 0x5000000u + (uint)s;
                    item.Flags = s switch
                    {
                        4 => 0x00200100u,
                        5 => 0xFFFFFFFFu,
                        _ => 0x00200000u | (uint)s,
                    };
                    item.CreationDate = 1700000000 + s;
                    if (s == 2)
                    {
                        item.GroupID = Ids.Account(950);
                        item.GroupOwned = true;
                    }
                    if (s == 3)
                    {
                        item.SaleType = 2;
                        item.SalePrice = 12345;
                    }
                    if (s == 1)
                    {
                        item.InvType = 200;
                        item.AssetType = 201;
                    }
                });
        }
        AddSeedItem(Ids.OldItem(900, 10), walker, deepId, "DeepItem", "deep desc", item =>
        {
            item.AssetID = Ids.Asset(900, 10);
            item.CreatorId = Ids.Account(920).ToString();
            item.BasePermissions = 0x6000000Au;
            item.CurrentPermissions = 0x7000000Bu;
            item.EveryOnePermissions = 0x0F0F0F0Fu;
            item.NextPermissions = 0xA5A50000u;
            item.GroupPermissions = 0x12345678u;
            item.Flags = 0x0020000Au;
            item.CreationDate = 1700000010;
        });
        AddSeedItem(Ids.OldItem(900, 11), walker, deepId, "DeepItem2", "", item =>
        {
            item.AssetID = Ids.Asset(900, 11);
            item.CreatorId = Ids.Account(921).ToString();
            item.BasePermissions = 0x0BADF00Du;
            item.CurrentPermissions = 0x12345678u;
            item.EveryOnePermissions = 0x80000000u;
            item.NextPermissions = 0u;
            item.GroupPermissions = 0xDEADBEEFu;
            item.Flags = 0x002000FFu;
            item.CreationDate = 0;
        });

        InventoryFolderBase root = scene.InventoryService.GetRootFolder(walker);
        if (root == null)
            throw new InvalidOperationException("the walker has no root folder");
        UUID transaction = new("99999999-8888-4777-8666-000000000900");
        var order = new JsonArray();
        var inputs = new JsonArray();
        JsonArray packets = PacketWalk.Walk(walker, transaction, root, scene.InventoryService, order, inputs);
        var section = new JsonObject { ["walker"] = walker.ToString(), ["transaction"] = transaction.ToString() };
        section["folders"] = SeedRows(900, rootId, lootId, deepId, emptyId, walker);
        section["inputs"] = inputs;
        section["content_order"] = order;
        section["packets"] = packets;
        return new JsonArray { section };
    }

    void AddSeedFolder(UUID id, UUID owner, string name, UUID parent)
    {
        if (!scene.InventoryService.AddFolder(new InventoryFolderBase(id, name, owner, (short)FolderType.None, parent, 1)))
            throw new InvalidOperationException($"the walker folder {name} was refused");
    }

    void AddSeedItem(UUID id, UUID owner, UUID folder, string name, string description,
        Action<InventoryItemBase> extra = null)
    {
        InventoryItemBase item = new(id, owner)
        {
            Folder = folder,
            Name = name,
            Description = description,
            AssetID = Ids.Asset(900, 0),
            AssetType = 1,
            InvType = 1,
            CreatorId = owner.ToString(),
            CreationDate = 1700000000,
        };
        extra?.Invoke(item);
        if (!scene.InventoryService.AddItem(item))
            throw new InvalidOperationException($"the walker item {name} was refused");
    }

    static JsonArray SeedRows(int n, UUID rootId, UUID lootId, UUID deepId, UUID emptyId, UUID walker)
    {
        var rows = new JsonArray();
        (UUID id, string name, UUID parent)[] seed =
        [
            (rootId, "My Inventory", UUID.Zero),
            (lootId, "Loot", rootId),
            (deepId, "Deep", lootId),
            (emptyId, "Empty", rootId),
        ];
        foreach ((UUID id, string name, UUID parent) in seed)
        {
            rows.Add(new JsonObject
            {
                ["kind"] = "folder",
                ["id"] = id.ToString(),
                ["name"] = name,
                ["parent"] = parent.ToString(),
                // The seeded type, read off the enum the seed passed rather
                // than off the block output, so the folder mapping compares
                // against an input and not its own result.
                ["type"] = (int)(short)FolderType.None,
                ["owner"] = walker.ToString(),
            });
        }
        return rows;
    }

    /// Replaces the machine state — the scratch directory and the listener's
    /// port — on every string in the document, so the fixture is the same
    /// text on every host.
    void FoldVolatile(JsonNode node)
    {
        switch (node)
        {
            case JsonObject obj:
                foreach (KeyValuePair<string, JsonNode> entry in obj.ToList())
                {
                    JsonNode child = entry.Value;
                    if (child is JsonValue value && value.TryGetValue<string>(out string text))
                    {
                        string folded = Fold(text);
                        if (!ReferenceEquals(folded, text))
                            obj[entry.Key] = JsonValue.Create(folded);
                    }
                    else if (child != null)
                    {
                        FoldVolatile(child);
                    }
                }
                break;
            case JsonArray array:
                for (int i = 0; i < array.Count; i++)
                {
                    JsonNode child = array[i];
                    if (child is JsonValue value && value.TryGetValue<string>(out string text))
                    {
                        string folded = Fold(text);
                        if (!ReferenceEquals(folded, text))
                            array[i] = JsonValue.Create(folded);
                    }
                    else if (child != null)
                    {
                        FoldVolatile(child);
                    }
                }
                break;
        }
    }

    string Fold(string text) =>
        text.Replace(scratch, "{scratch}").Replace(http.HostPort, "{http-host}");

    // ---- the Part B stubs ----

    object InventoryCall(string method, object[] args, PartBState state)
    {
        switch (method)
        {
            case nameof(IInventoryService.GetRootFolder):
            {
                UUID userId = (UUID)args[0];
                List<InventoryFolderBase> candidates = state.Seed
                    .Where(f => f.Owner == userId && f.ParentID == UUID.Zero)
                    .ToList();
                if (candidates.Count == 0)
                    return null;
                return candidates.FirstOrDefault(f => f.Name == InventoryFolderBase.ROOT_FOLDER_NAME)
                    ?? candidates[0];
            }
            case nameof(IInventoryService.GetFolderContent):
            {
                UUID principal = (UUID)args[0];
                UUID folderId = (UUID)args[1];
                return new InventoryCollection
                {
                    OwnerID = principal,
                    FolderID = folderId,
                    Folders = state.Seed.Where(f => f.ParentID == folderId).ToList(),
                    Items = new List<InventoryItemBase>(),
                };
            }
            case nameof(IInventoryService.AddFolder):
            {
                var folder = (InventoryFolderBase)args[0];
                state.Calls.Add(new FolderCall(folder));
                return true;
            }
            case nameof(IInventoryService.AddItem):
            {
                var item = (InventoryItemBase)args[0];
                state.Calls.Add(new ItemCall(item));
                return !state.Refuse.Contains(item.Name);
            }
            default:
                throw new NotSupportedException($"the inventory stub was asked for {method}");
        }
    }

    object AssetCall(string method, object[] args, PartBState state)
    {
        if (method == nameof(IAssetService.Store))
        {
            var asset = (AssetBase)args[0];
            byte[] data = asset.Data ?? [];
            var row = new JsonObject
            {
                ["asset_id"] = asset.FullID.ToString(),
                ["name"] = asset.Name,
                ["type"] = asset.Type,
                // The constructor's fourth argument is the creator id, not a
                // local id: `AssetBase.cs` 106-124 keeps it as the metadata's
                // `CreatorID`, and `LoadAsset` 561 passes `UUID.Zero.ToString()`.
                ["creator_id"] = asset.CreatorID ?? "",
                ["data_length"] = data.Length,
                // Q686: the rewritten bytes are the row's evidence, so the row
                // carries their digest the way `oar-assets-oracle` does.
                ["data_sha256"] = Convert.ToHexString(SHA256.HashData(data)).ToLowerInvariant(),
            };
            // An object member's stored bytes are the document the pin's writer
            // emitted after the rewrite, so the row also names the fields the
            // row's evidence is about: every part's and every task item's owner,
            // creator and group, and whether the document still carries the
            // script state the archive's member brought (TB164).
            if (asset.Type == (sbyte)AssetType.Object)
                row["object"] = DecodeObject(data);
            state.Stores.Add(row);
            // `IAssetService.Store` answers the asset's id, or `string.Empty`
            // when it failed (IAssetService.cs 90-96), and the load discards it
            // (564). Returning anything else makes the dispatch proxy's cast to
            // the declared type throw, and `Execute` swallows that: the store is
            // recorded and the run stops before its summary line.
            return asset.FullID.ToString();
        }
        throw new NotSupportedException($"the asset stub was asked for {method}");
    }

    /// The stored document read back with the same model the port's reader
    /// fills, field for field in the same order: `SceneObjectPart` elements in
    /// document order, each with its task inventory's items. The two counts at
    /// the end are text counts, not parses: `SaveScriptedState` writes the
    /// wrapper only when the live engines answer something, and a deserialized
    /// group's engines never do, so the drop TB164 describes shows here as a
    /// zero count over a member that carried the block. A coalesced member
    /// adds the flag, and its parts are every group's under
    /// `<CoalescedObject>`, in document order: the wrapper elements carry the
    /// geometry and their inner `SceneObjectGroup` child is each group's own
    /// XML, which is the slice the port's coalesced reader hands its model.
    static JsonObject DecodeObject(byte[] data)
    {
        string text = Encoding.UTF8.GetString(data);
        if (text.EndsWith('\0'))
            text = text[..^1];
        var row = new JsonObject();
        bool coalesced = text.Contains("<CoalescedObject", StringComparison.Ordinal);
        if (coalesced)
            row["coalesced"] = true;
        XDocument doc;
        try
        {
            doc = XDocument.Parse(text);
        }
        catch (Exception)
        {
            // A member the pin stored must parse; the key says otherwise.
            row["unreadable"] = true;
            return row;
        }
        var parts = new JsonArray();
        if (coalesced)
        {
            foreach (XElement wrapper in doc.Root!.Elements("SceneObjectGroup"))
                AddParts(parts, wrapper.Element("SceneObjectGroup") ?? wrapper);
        }
        else
        {
            AddParts(parts, doc);
        }
        row["parts"] = parts;
        row["group_script_states"] = Count(text, "<GroupScriptStates");
        row["saved_script_states"] = Count(text, "<SavedScriptState");
        return row;
    }

    /// The parts in `scope`, in document order, each with its task inventory's
    /// items — the fields the port's reader fills and the rewrite moves. The
    /// scope is the whole document for a single-group member and one group's
    /// wrapper for a coalesced one, so it takes the common container type.
    static void AddParts(JsonArray parts, XContainer scope)
    {
        foreach (XElement part in scope.Descendants("SceneObjectPart"))
        {
            var items = new JsonArray();
            XElement inventory = part.Element("TaskInventory");
            if (inventory != null)
            {
                foreach (XElement item in inventory.Elements("TaskInventoryItem"))
                {
                    items.Add(new JsonObject
                    {
                        ["asset_id"] = Element(item, "AssetID"),
                        ["owner_id"] = Element(item, "OwnerID"),
                        ["creator_id"] = Element(item, "CreatorID"),
                        ["creator_data"] = Element(item, "CreatorData"),
                        ["group_id"] = Element(item, "GroupID"),
                    });
                }
            }
            parts.Add(new JsonObject
            {
                ["uuid"] = Element(part, "UUID"),
                ["owner_id"] = Element(part, "OwnerID"),
                ["creator_id"] = Element(part, "CreatorID"),
                ["creator_data"] = Element(part, "CreatorData"),
                ["group_id"] = Element(part, "GroupID"),
                ["last_owner_id"] = Element(part, "LastOwnerID"),
                ["items"] = items,
            });
        }
    }

    /// An element's text, or the empty string when it is absent or empty — the
    /// same reading `string.IsNullOrEmpty` gives the C# property and the same
    /// reading the port's reader gives its `Option`.
    static string Element(XElement parent, string name) =>
        parent.Element(name)?.Value ?? "";

    static int Count(string text, string needle)
    {
        int count = 0;
        int at = 0;
        while ((at = text.IndexOf(needle, at, StringComparison.Ordinal)) >= 0)
        {
            count++;
            at += needle.Length;
        }
        return count;
    }

    object AccountCall(string method, object[] args, List<UserAccount> accounts)
    {
        if (method == nameof(IUserAccountService.GetUserAccount))
        {
            string first = (string)args[1];
            string last = (string)args[2];
            return accounts.FirstOrDefault(a => a.FirstName == first && a.LastName == last);
        }
        throw new NotSupportedException($"the account stub was asked for {method}");
    }

    // ---- the tree dump ----

    void DumpFolder(InventoryFolderBase folder, JsonArray rows, long start, long end)
    {
        rows.Add(FolderRow(folder));
        InventoryCollection content = scene.InventoryService.GetFolderContent(folder.Owner, folder.ID);
        foreach (InventoryItemBase item in content.Items)
            rows.Add(ItemRow(item, start, end));
        foreach (InventoryFolderBase child in content.Folders)
            DumpFolder(child, rows, start, end);
    }

    static JsonObject FolderRow(InventoryFolderBase folder) => new()
    {
        ["kind"] = "folder",
        ["id"] = folder.ID.ToString(),
        ["name"] = folder.Name,
        ["type"] = (int)folder.Type,
        ["parent"] = folder.ParentID.ToString(),
        ["version"] = (int)folder.Version,
    };

    static JsonObject ItemRow(InventoryItemBase item, long start, long end)
    {
        JsonNode creation = item.CreationDate >= start - 5 && item.CreationDate <= end + 5
            ? JsonValue.Create("<now>")
            : JsonValue.Create(item.CreationDate);
        return new JsonObject
        {
            ["kind"] = "item",
            ["id"] = item.ID.ToString(),
            ["folder"] = item.Folder.ToString(),
            ["name"] = item.Name,
            ["description"] = item.Description,
            ["inv_type"] = item.InvType,
            ["asset_id"] = item.AssetID.ToString(),
            ["asset_type"] = item.AssetType,
            ["sale_type"] = item.SaleType,
            ["sale_price"] = item.SalePrice,
            ["base_permissions"] = item.BasePermissions,
            ["current_permissions"] = item.CurrentPermissions,
            ["everyone_permissions"] = item.EveryOnePermissions,
            ["next_permissions"] = item.NextPermissions,
            ["group_permissions"] = item.GroupPermissions,
            ["group_id"] = item.GroupID.ToString(),
            ["group_owned"] = item.GroupOwned,
            ["flags"] = item.Flags,
            ["creation_date"] = creation,
            ["experience_id"] = item.ExperienceID.ToString(),
            ["creator_id"] = item.CreatorId == null ? null : JsonValue.Create(item.CreatorId),
            ["creator_data"] = item.CreatorData ?? "",
        };
    }

    /// Folds the mintable fields of one row: the ids and parents of folders,
    /// the id, folder and asset id of items. The asset id folds because a
    /// link item's is the remapped target id the load minted.
    static void FoldRow(JsonObject row, Tokenizer tokenizer)
    {
        row["id"] = JsonValue.Create(tokenizer.Fold(row["id"]!.GetValue<string>()));
        switch (row["kind"]!.GetValue<string>())
        {
            case "folder":
                row["parent"] = JsonValue.Create(tokenizer.Fold(row["parent"]!.GetValue<string>()));
                break;
            case "item":
                row["folder"] = JsonValue.Create(tokenizer.Fold(row["folder"]!.GetValue<string>()));
                // Only a link item's asset id is the remapped target id the
                // load minted; an ordinary item's asset id is the archive's
                // own literal and compares as written.
                if (row["asset_type"]!.GetValue<int>() == 24)
                    row["asset_id"] = JsonValue.Create(tokenizer.Fold(row["asset_id"]!.GetValue<string>()));
                break;
            default:
                throw new InvalidOperationException($"unknown row kind {row["kind"]}");
        }
    }

    static List<string> SeedIds(CaseSpec spec)
    {
        var ids = new List<string>();
        foreach (AccountSpec account in spec.Accounts)
            ids.Add(account.Id.ToString());
        foreach (FolderSpec folder in spec.Folders)
            ids.Add(folder.Id.ToString());
        return ids;
    }

    static InventoryFolderBase ToFolder(FolderSpec folder) =>
        new(folder.Id, folder.Name, folder.Owner, folder.Type, folder.Parent, folder.Version);

    static InventoryItemBase ToItem(SeedItemSpec item) =>
        new(item.Id, item.Owner)
        {
            Folder = item.Folder,
            Name = item.Name,
            Description = item.Description,
            AssetID = item.AssetId,
            AssetType = item.AssetType,
            InvType = item.InvType,
            CreatorId = item.CreatorId,
            CreatorData = item.CreatorData,
            CreationDate = item.CreationDate,
            BasePermissions = item.BasePermissions,
            CurrentPermissions = item.CurrentPermissions,
            EveryOnePermissions = item.EveryOnePermissions,
            NextPermissions = item.NextPermissions,
            SaleType = item.SaleType,
            SalePrice = item.SalePrice,
            Flags = item.Flags,
            GroupID = item.GroupId,
            GroupOwned = item.GroupOwned,
        };

    /// The realistic save: the module's own archive of the source user's tree
    /// contents, with the default options. The write request's stream
    /// constructor hands the stream to the tar writer as it is; the
    /// production file save wraps the file in a GZipStream first
    /// (`InventoryArchiveWriteRequest` 105–117) and the load reads through a
    /// GZipStream, so this wraps the memory stream the same way and returns
    /// the bytes a saved `user-inventory.iar` carries.
    public byte[] SaveTree(CaseSpec spec, UUID source)
    {
        AccountSpec account = spec.Accounts.First(a => a.Id == source);
        using var raw = new MemoryStream();
        using var gz = new GZipStream(raw, CompressionMode.Compress, true);
        bool saved = Module.ArchiveInventory(
            UUID.Zero, account.First, account.Last, "/", account.Password, gz,
            new Dictionary<string, object>());
        if (!saved)
            throw new InvalidOperationException($"{spec.Name}: the save returned false");
        gz.Dispose();
        return raw.ToArray();
    }

    static long NowSeconds() => DateTimeOffset.UtcNow.ToUnixTimeSeconds();

    static JsonArray ArrayNode(string[] values)
    {
        var array = new JsonArray();
        foreach (string value in values)
            array.Add(value);
        return array;
    }
}

sealed class EventRecord
{
    public bool Succeeded;
    public int LoadCount;
    public string Exception;
}

sealed record FolderCall(InventoryFolderBase Folder);
sealed record ItemCall(InventoryItemBase Item);

sealed class PartBState
{
    public List<InventoryFolderBase> Seed = new();
    public List<object> Calls = new();
    public List<JsonObject> Stores = new();
    public HashSet<string> Refuse = new();
}

/// The log recorder: the same factory swap LogCapture uses, keeping the level
/// and the logger category beside every message. The authentication service's
/// own logger stays out of the record: its lines depend on how the scene wires
/// that service (whether its user account service is present), and the port
/// models the load's log stream alone.
sealed class LogRecorder : ILoggerFactory
{
    readonly List<(string Category, LogLevel Level, string Message)> entries = new();

    public void Clear()
    {
        lock (entries)
            entries.Clear();
    }

    static bool Recorded(string category) =>
        !category.Contains("PasswordAuthenticationService", StringComparison.Ordinal) &&
        !category.Contains("AuthenticationServiceBase", StringComparison.Ordinal);

    public JsonArray JsonRows()
    {
        var rows = new JsonArray();
        lock (entries)
        {
            foreach ((string category, LogLevel level, string message) in entries)
            {
                if (!Recorded(category))
                    continue;
                rows.Add(new JsonObject { ["level"] = level.ToString(), ["message"] = message });
            }
        }
        return rows;
    }

    public ILogger CreateLogger(string categoryName) => new Recorder(this, categoryName);
    public void AddProvider(ILoggerProvider provider) { }
    public void Dispose() { }

    sealed class Recorder : ILogger
    {
        readonly LogRecorder owner;
        readonly string category;
        public Recorder(LogRecorder owner, string category)
        {
            this.owner = owner;
            this.category = category;
        }
        public IDisposable BeginScope<TState>(TState state) where TState : notnull => NullScope.Instance;
        public bool IsEnabled(LogLevel logLevel) => true;
        public void Log<TState>(LogLevel logLevel, EventId eventId, TState state, Exception exception,
            Func<TState, Exception, string> formatter)
        {
            lock (owner.entries)
                owner.entries.Add((category, logLevel, formatter(state, exception)));
        }
    }

    sealed class NullScope : IDisposable
    {
        public static readonly NullScope Instance = new();
        public void Dispose() { }
    }
}

/// The minted-id tokenizer: seeded ids stay literal, every other id takes
/// `<uuid:N>` in first-appearance order.
sealed class Tokenizer
{
    readonly HashSet<string> seed;
    readonly Dictionary<string, string> map = new();

    public Tokenizer(List<string> seed) => this.seed = new HashSet<string>(seed);

    public string Fold(string id)
    {
        if (seed.Contains(id))
            return id;
        if (!map.TryGetValue(id, out string token))
        {
            token = $"<uuid:{map.Count}>";
            map[id] = token;
        }
        return token;
    }
}

/// The dispatch proxy the OAR oracles use: one handler answers every
/// interface call, so the stub records the unexpected call by throwing.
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

/// The module subclass: the console handler is protected, and the oracle
/// drives it directly.
sealed class IarModule : InventoryArchiverModule
{
    public void RunLoadInv(string module, string[] cmdparams) =>
        HandleLoadInvConsoleCommand(module, cmdparams);
}

/// The synthetic archive builders. The writer's header fields are constants
/// and the gzip stream carries no timestamp, so the same members produce the
/// same bytes on every run.
static class Archive
{
    public static byte[] Gzip(Action<TarArchiveWriter> write)
    {
        using var raw = new MemoryStream();
        using (var gz = new GZipStream(raw, CompressionMode.Compress, true))
        {
            var writer = new TarArchiveWriter(gz);
            write(writer);
            // Close writes the end blocks and closes the gzip stream, which
            // flushes it into `raw`.
            writer.Close();
        }
        return raw.ToArray();
    }

    /// The control file's shape: the loader reads the two attributes and
    /// nothing else.
    public static string Control(string major = "0", string minor = "3") =>
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n" +
        $"<archive major_version=\"{major}\" minor_version=\"{minor}\">\n" +
        "  <assets_included>False</assets_included>\n" +
        "</archive>\n";

    /// `EscapeArchivePath`, the mirror of the writer's naming.
    public static string Escape(string name) => name.Replace("&", "&amp;").Replace("/", "&#47;");

    public static string Dir(string escapedName, UUID sourceId) =>
        $"inventory/{escapedName}__{sourceId}";

    public static string Under(string parentPath, string escapedName, UUID sourceId) =>
        $"{parentPath}/{escapedName}__{sourceId}";

    public static string ItemFile(string dirPath, string name, UUID oldId) =>
        $"{dirPath}/{Escape(name)}__{oldId}.xml";

    public static string ItemFileAtRoot(string name, UUID oldId) =>
        $"inventory/{Escape(name)}__{oldId}.xml";

    /// One item member with the fields every loadable item needs: a creator
    /// the resolver accepts, an asset id and type, and the name. The caller
    /// appends its own elements for the interesting fields.
    public static string ItemXml(UUID oldId, string name, UUID assetId, string creatorId, string extra = "") =>
        "<InventoryItem>" +
        $"<ID>{oldId}</ID>" +
        $"<Name>{name}</Name>" +
        $"<AssetID>{assetId}</AssetID>" +
        "<AssetType>1</AssetType>" +
        "<InvType>1</InvType>" +
        $"<CreatorUUID>{creatorId}</CreatorUUID>" +
        extra +
        "</InventoryItem>";

    public static string AssetMember(UUID assetId, string extension) =>
        $"assets/{assetId}{extension}";
}

/// The case list. Every id derives from the case index, so the runs are
/// reproducible and no two cases collide.
static class CaseList
{
    public const string Pw = "pw";

    public static List<CaseSpec> Cases()
    {
        var cases = new List<CaseSpec>();
        int n = 0;

        // 1. plain-load: the whole placement — folders, a nested chain, an
        // item at the root, items under folders, a clock-default creation
        // date and a literal one.
        {
            int c = n++;
            UUID user = Ids.Account(c);
            UUID root = Ids.Folder(c, 0);
            string creator = user.ToString();
            var loot = Ids.SourceFolder(c, 1);
            var deep = Ids.SourceFolder(c, 2);
            cases.Add(new CaseSpec
            {
                Name = "plain-load",
                User = user,
                Accounts = [ new AccountSpec { Id = user, First = "Percy", Last = "Shelley", Password = Pw } ],
                Folders = { new FolderSpec { Id = root, Owner = user, Name = "My Inventory", Type = (short)FolderType.None } },
                Command = ["load", "iar", "Percy", "Shelley", "", Pw, Oracle.ArchiveName],
                InvPath = "",
                BuildArchive = (_, _) => Archive.Gzip(w =>
                {
                    w.WriteFile("archive.xml", Archive.Control());
                    w.WriteDir(Archive.Dir("Loot", loot));
                    w.WriteDir(Archive.Under(Archive.Dir("Loot", loot), "Deep", deep));
                    w.WriteFile(
                        Archive.ItemFile(Archive.Under(Archive.Dir("Loot", loot), "Deep", deep), "Potion", Ids.OldItem(c, 2)),
                        Archive.ItemXml(Ids.OldItem(c, 2), "Potion", Ids.Asset(c, 2), creator,
                            "<CreationDate>987654321</CreationDate>"));
                    w.WriteFile(
                        Archive.ItemFile(Archive.Dir("Loot", loot), "Sword", Ids.OldItem(c, 1)),
                        Archive.ItemXml(Ids.OldItem(c, 1), "Sword", Ids.Asset(c, 1), creator,
                            "<CreationDate>1234567890</CreationDate><Description>A sword</Description>"));
                    w.WriteFile(
                        Archive.ItemFileAtRoot("Note", Ids.OldItem(c, 0)),
                        Archive.ItemXml(Ids.OldItem(c, 0), "Note", Ids.Asset(c, 0), creator));
                }),
            });
        }

        // 2. deep-chain: six levels of folders and an item in each.
        {
            int c = n++;
            UUID user = Ids.Account(c);
            UUID root = Ids.Folder(c, 0);
            string creator = user.ToString();
            var levels = Enumerable.Range(0, 6).Select(s => Ids.SourceFolder(c, s)).ToArray();
            cases.Add(new CaseSpec
            {
                Name = "deep-chain",
                User = user,
                Accounts = [ new AccountSpec { Id = user, First = "Percy", Last = "Shelley", Password = Pw } ],
                Folders = { new FolderSpec { Id = root, Owner = user, Name = "My Inventory", Type = (short)FolderType.None } },
                Command = ["load", "iar", "Percy", "Shelley", "", Pw, Oracle.ArchiveName],
                InvPath = "",
                BuildArchive = (_, _) => Archive.Gzip(w =>
                {
                    w.WriteFile("archive.xml", Archive.Control());
                    string path = "inventory";
                    for (int s = 0; s < levels.Length; s++)
                    {
                        w.WriteDir($"{path}/L{s + 1}__{levels[s]}");
                        path += $"/L{s + 1}__{levels[s]}";
                    }
                    // The writer saves the deepest contents first.
                    for (int s = levels.Length - 1; s >= 0; s--)
                    {
                        string dir = "inventory";
                        for (int t = 0; t <= s; t++)
                            dir += $"/L{t + 1}__{levels[t]}";
                        w.WriteFile(
                            Archive.ItemFile(dir, $"Item{s + 1}", Ids.OldItem(c, s)),
                            Archive.ItemXml(Ids.OldItem(c, s), $"Item{s + 1}", Ids.Asset(c, s), creator));
                    }
                }),
            });
        }

        // 3. nested-inv-path: the destination path names two seeded folders.
        {
            int c = n++;
            UUID user = Ids.Account(c);
            UUID root = Ids.Folder(c, 0);
            UUID loot = Ids.Folder(c, 1);
            UUID deep = Ids.Folder(c, 2);
            string creator = user.ToString();
            cases.Add(new CaseSpec
            {
                Name = "nested-inv-path",
                User = user,
                Accounts = [ new AccountSpec { Id = user, First = "Percy", Last = "Shelley", Password = Pw } ],
                Folders =
                {
                    new FolderSpec { Id = root, Owner = user, Name = "My Inventory", Type = (short)FolderType.None },
                    new FolderSpec { Id = loot, Owner = user, Name = "Loot", Parent = root },
                    new FolderSpec { Id = deep, Owner = user, Name = "Deep", Parent = loot },
                },
                Command = ["load", "iar", "Percy", "Shelley", "Loot/Deep", Pw, Oracle.ArchiveName],
                InvPath = "Loot/Deep",
                BuildArchive = (_, _) => Archive.Gzip(w =>
                {
                    w.WriteFile("archive.xml", Archive.Control());
                    w.WriteFile(
                        Archive.ItemFileAtRoot("Thing", Ids.OldItem(c, 0)),
                        Archive.ItemXml(Ids.OldItem(c, 0), "Thing", Ids.Asset(c, 0), creator));
                }),
            });
        }

        // 4/5. merge-existing and merge-short: the same load twice, once with
        // --merge and once with -m, into a tree that already has Loot. Every
        // case takes its own index: the oracle's scene is shared across cases,
        // so a second case may not re-seed the first case's folder ids (the
        // service refuses a known id silently, and the seed asserts true).
        foreach (string[] command in new[]
        {
            new[] { "load", "iar", "--merge", "Percy", "Shelley", "", Pw, Oracle.ArchiveName },
            new[] { "load", "iar", "-m", "Percy", "Shelley", "", Pw, Oracle.ArchiveName },
        })
        {
            int c = n++;
            bool mergeFlag = command[2] == "--merge";
            UUID user = Ids.Account(c);
            UUID root = Ids.Folder(c, 0);
            UUID loot = Ids.Folder(c, 1);
            string creator = user.ToString();
            var sourceLoot = Ids.SourceFolder(c, 1);
            byte[] archive = Archive.Gzip(w =>
            {
                w.WriteFile("archive.xml", Archive.Control());
                w.WriteDir(Archive.Dir("Loot", sourceLoot));
                w.WriteFile(
                    Archive.ItemFile(Archive.Dir("Loot", sourceLoot), "MergeItem", Ids.OldItem(c, 0)),
                    Archive.ItemXml(Ids.OldItem(c, 0), "MergeItem", Ids.Asset(c, 0), creator));
            });
            cases.Add(new CaseSpec
            {
                Name = mergeFlag ? "merge-existing" : "merge-short",
                User = user,
                Accounts = [ new AccountSpec { Id = user, First = "Percy", Last = "Shelley", Password = Pw } ],
                Folders =
                {
                    new FolderSpec { Id = root, Owner = user, Name = "My Inventory", Type = (short)FolderType.None },
                    new FolderSpec { Id = loot, Owner = user, Name = "Loot", Parent = root },
                },
                Command = command,
                InvPath = "",
                Merge = mergeFlag,
                BuildArchive = (_, _) => archive,
            });
        }

        // 6. merge-plain-throws: a component without the separator throws
        // under merge, before anything is placed.
        {
            int c = n++;
            UUID user = Ids.Account(c);
            UUID root = Ids.Folder(c, 0);
            cases.Add(new CaseSpec
            {
                Name = "merge-plain-throws",
                User = user,
                Accounts = [ new AccountSpec { Id = user, First = "Percy", Last = "Shelley", Password = Pw } ],
                Folders = { new FolderSpec { Id = root, Owner = user, Name = "My Inventory", Type = (short)FolderType.None } },
                Command = ["load", "iar", "--merge", "Percy", "Shelley", "", Pw, Oracle.ArchiveName],
                InvPath = "",
                Merge = true,
                BuildArchive = (_, _) => Archive.Gzip(w =>
                {
                    w.WriteFile("archive.xml", Archive.Control());
                    w.WriteDir("inventory/plaindir");
                }),
            });
        }

        // 7. merge-outfit-type: a child of the seeded My Outfits folder gets
        // the Outfit type.
        {
            int c = n++;
            UUID user = Ids.Account(c);
            UUID root = Ids.Folder(c, 0);
            UUID outfits = Ids.Folder(c, 1);
            string creator = user.ToString();
            var sourceOutfits = Ids.SourceFolder(c, 1);
            var sourceOutfit1 = Ids.SourceFolder(c, 2);
            cases.Add(new CaseSpec
            {
                Name = "merge-outfit-type",
                User = user,
                Accounts = [ new AccountSpec { Id = user, First = "Percy", Last = "Shelley", Password = Pw } ],
                Folders =
                {
                    new FolderSpec { Id = root, Owner = user, Name = "My Inventory", Type = (short)FolderType.None },
                    new FolderSpec { Id = outfits, Owner = user, Name = "MyOutfits", Type = (short)FolderType.MyOutfits, Parent = root },
                },
                Command = ["load", "iar", "--merge", "Percy", "Shelley", "", Pw, Oracle.ArchiveName],
                InvPath = "",
                Merge = true,
                BuildArchive = (_, _) => Archive.Gzip(w =>
                {
                    w.WriteFile("archive.xml", Archive.Control());
                    string outfitsDir = Archive.Dir("MyOutfits", sourceOutfits);
                    string outfitDir = Archive.Under(outfitsDir, "Outfit1", sourceOutfit1);
                    w.WriteDir(outfitsDir);
                    w.WriteDir(outfitDir);
                    w.WriteFile(
                        Archive.ItemFile(outfitDir, "OutfitItem", Ids.OldItem(c, 0)),
                        Archive.ItemXml(Ids.OldItem(c, 0), "OutfitItem", Ids.Asset(c, 0), creator));
                }),
            });
        }

        // 8. bad-password: the command's password fails the check; the
        // request-level part still runs.
        {
            int c = n++;
            UUID user = Ids.Account(c);
            UUID root = Ids.Folder(c, 0);
            string creator = user.ToString();
            cases.Add(new CaseSpec
            {
                Name = "bad-password",
                User = user,
                Accounts = [ new AccountSpec { Id = user, First = "Percy", Last = "Shelley", Password = "right" } ],
                Folders = { new FolderSpec { Id = root, Owner = user, Name = "My Inventory", Type = (short)FolderType.None } },
                Command = ["load", "iar", "Percy", "Shelley", "", "wrong", Oracle.ArchiveName],
                InvPath = "",
                BuildArchive = (_, _) => Archive.Gzip(w =>
                {
                    w.WriteFile("archive.xml", Archive.Control());
                    w.WriteFile(
                        Archive.ItemFileAtRoot("Guarded", Ids.OldItem(c, 0)),
                        Archive.ItemXml(Ids.OldItem(c, 0), "Guarded", Ids.Asset(c, 0), creator));
                }),
            });
        }

        // 9. unknown-user: the name resolves to no account.
        {
            int c = n++;
            UUID user = Ids.Account(c);
            UUID root = Ids.Folder(c, 0);
            string creator = user.ToString();
            cases.Add(new CaseSpec
            {
                Name = "unknown-user",
                User = user,
                Accounts = [ new AccountSpec { Id = user, First = "Percy", Last = "Shelley", Password = Pw } ],
                Folders = { new FolderSpec { Id = root, Owner = user, Name = "My Inventory", Type = (short)FolderType.None } },
                Command = ["load", "iar", "Nobody", "Here", "", Pw, Oracle.ArchiveName],
                InvPath = "",
                BuildArchive = (_, _) => Archive.Gzip(w =>
                {
                    w.WriteFile("archive.xml", Archive.Control());
                    w.WriteFile(
                        Archive.ItemFileAtRoot("Unreachable", Ids.OldItem(c, 0)),
                        Archive.ItemXml(Ids.OldItem(c, 0), "Unreachable", Ids.Asset(c, 0), creator));
                }),
            });
        }

        // 10. missing-inv-path: the destination resolves to nothing, so the
        // load stops before the archive opens and no event fires.
        {
            int c = n++;
            UUID user = Ids.Account(c);
            UUID root = Ids.Folder(c, 0);
            cases.Add(new CaseSpec
            {
                Name = "missing-inv-path",
                User = user,
                Accounts = [ new AccountSpec { Id = user, First = "Percy", Last = "Shelley", Password = Pw } ],
                Folders = { new FolderSpec { Id = root, Owner = user, Name = "My Inventory", Type = (short)FolderType.None } },
                Command = ["load", "iar", "Percy", "Shelley", "Nonexistent", Pw, Oracle.ArchiveName],
                InvPath = "Nonexistent",
                BuildArchive = (_, _) => Archive.Gzip(w => w.WriteFile("archive.xml", Archive.Control())),
            });
        }

        // 11. ospa-found: the item's creator resolves to a seeded account.
        {
            int c = n++;
            UUID user = Ids.Account(c);
            UUID creatorAccount = Ids.Account(c, 1);
            UUID root = Ids.Folder(c, 0);
            cases.Add(new CaseSpec
            {
                Name = "ospa-found",
                User = user,
                Accounts =
                [
                    new AccountSpec { Id = user, First = "Percy", Last = "Shelley", Password = Pw },
                    new AccountSpec { Id = creatorAccount, First = "Found", Last = "Person", Password = Pw },
                ],
                Folders = { new FolderSpec { Id = root, Owner = user, Name = "My Inventory", Type = (short)FolderType.None } },
                Command = ["load", "iar", "Percy", "Shelley", "", Pw, Oracle.ArchiveName],
                InvPath = "",
                BuildArchive = (_, _) => Archive.Gzip(w =>
                {
                    w.WriteFile("archive.xml", Archive.Control());
                    w.WriteFile(
                        Archive.ItemFileAtRoot("Created", Ids.OldItem(c, 0)),
                        Archive.ItemXml(Ids.OldItem(c, 0), "Created", Ids.Asset(c, 0), "ospa:n=Found Person"));
                }),
            });
        }

        // 12. ospa-modes: found, missing, unseparated, non-tuple, and a
        // creator id that survives because its data is not empty.
        {
            int c = n++;
            UUID user = Ids.Account(c);
            UUID root = Ids.Folder(c, 0);
            cases.Add(new CaseSpec
            {
                Name = "ospa-modes",
                User = user,
                Accounts =
                [
                    new AccountSpec { Id = user, First = "Percy", Last = "Shelley", Password = Pw },
                    new AccountSpec { Id = Ids.Account(c, 1), First = "Found", Last = "Person", Password = Pw },
                ],
                Folders = { new FolderSpec { Id = root, Owner = user, Name = "My Inventory", Type = (short)FolderType.None } },
                Command = ["load", "iar", "Percy", "Shelley", "", Pw, Oracle.ArchiveName],
                InvPath = "",
                BuildArchive = (_, _) => Archive.Gzip(w =>
                {
                    w.WriteFile("archive.xml", Archive.Control());
                    w.WriteFile(
                        Archive.ItemFileAtRoot("OspFound", Ids.OldItem(c, 0)),
                        Archive.ItemXml(Ids.OldItem(c, 0), "OspFound", Ids.Asset(c, 0), "ospa:n=Found Person"));
                    w.WriteFile(
                        Archive.ItemFileAtRoot("OspMissing", Ids.OldItem(c, 1)),
                        Archive.ItemXml(Ids.OldItem(c, 1), "OspMissing", Ids.Asset(c, 1), "ospa:n=Missing Person"));
                    w.WriteFile(
                        Archive.ItemFileAtRoot("OspUnseparated", Ids.OldItem(c, 2)),
                        Archive.ItemXml(Ids.OldItem(c, 2), "OspUnseparated", Ids.Asset(c, 2), "ospa:nUnseparated"));
                    w.WriteFile(
                        Archive.ItemFileAtRoot("OspGarbage", Ids.OldItem(c, 3)),
                        Archive.ItemXml(Ids.OldItem(c, 3), "OspGarbage", Ids.Asset(c, 3), "ospa:garbage"));
                    w.WriteFile(
                        Archive.ItemFileAtRoot("OspKept", Ids.OldItem(c, 4)),
                        Archive.ItemXml(Ids.OldItem(c, 4), "OspKept", Ids.Asset(c, 4), "ospa:nUnseparated",
                            "<CreatorData>url</CreatorData>"));
                }),
            });
        }

        // 13. ospa-null-creator: no creator element at all, so the resolver
        // throws on the null and the load fails after the folder placement.
        {
            int c = n++;
            UUID user = Ids.Account(c);
            UUID root = Ids.Folder(c, 0);
            var sourceLoot = Ids.SourceFolder(c, 1);
            cases.Add(new CaseSpec
            {
                Name = "ospa-null-creator",
                User = user,
                Accounts = [ new AccountSpec { Id = user, First = "Percy", Last = "Shelley", Password = Pw } ],
                Folders = { new FolderSpec { Id = root, Owner = user, Name = "My Inventory", Type = (short)FolderType.None } },
                Command = ["load", "iar", "Percy", "Shelley", "", Pw, Oracle.ArchiveName],
                InvPath = "",
                BuildArchive = (_, _) => Archive.Gzip(w =>
                {
                    w.WriteFile("archive.xml", Archive.Control());
                    string lootDir = Archive.Dir("Loot", sourceLoot);
                    w.WriteDir(lootDir);
                    w.WriteFile(
                        Archive.ItemFile(lootDir, "NoCreator", Ids.OldItem(c, 0)),
                        "<InventoryItem>" +
                        $"<ID>{Ids.OldItem(c, 0)}</ID>" +
                        "<Name>NoCreator</Name>" +
                        $"<AssetID>{Ids.Asset(c, 0)}</AssetID>" +
                        "<AssetType>1</AssetType>" +
                        "</InventoryItem>");
                }),
            });
        }

        // 14. link-load: a link item deferred to the end, remapped to its
        // target's new id.
        {
            int c = n++;
            UUID user = Ids.Account(c);
            UUID root = Ids.Folder(c, 0);
            string creator = user.ToString();
            cases.Add(new CaseSpec
            {
                Name = "link-load",
                User = user,
                Accounts = [ new AccountSpec { Id = user, First = "Percy", Last = "Shelley", Password = Pw } ],
                Folders = { new FolderSpec { Id = root, Owner = user, Name = "My Inventory", Type = (short)FolderType.None } },
                Command = ["load", "iar", "Percy", "Shelley", "", Pw, Oracle.ArchiveName],
                InvPath = "",
                BuildArchive = (_, _) => Archive.Gzip(w =>
                {
                    w.WriteFile("archive.xml", Archive.Control());
                    w.WriteFile(
                        Archive.ItemFileAtRoot("Targety", Ids.OldItem(c, 0)),
                        Archive.ItemXml(Ids.OldItem(c, 0), "Targety", Ids.Asset(c, 0), creator));
                    w.WriteFile(
                        Archive.ItemFileAtRoot("Linky", Ids.OldItem(c, 1)),
                        "<InventoryItem>" +
                        $"<ID>{Ids.OldItem(c, 1)}</ID>" +
                        "<Name>Linky</Name>" +
                        $"<AssetID>{Ids.OldItem(c, 0)}</AssetID>" +
                        "<AssetType>24</AssetType>" +
                        "<InvType>1</InvType>" +
                        $"<CreatorUUID>{creator}</CreatorUUID>" +
                        "</InventoryItem>");
                }),
            });
        }

        // 15. link-missing-target: the link points at an id the archive never
        // carries, so it is skipped in silence.
        {
            int c = n++;
            UUID user = Ids.Account(c);
            UUID root = Ids.Folder(c, 0);
            string creator = user.ToString();
            cases.Add(new CaseSpec
            {
                Name = "link-missing-target",
                User = user,
                Accounts = [ new AccountSpec { Id = user, First = "Percy", Last = "Shelley", Password = Pw } ],
                Folders = { new FolderSpec { Id = root, Owner = user, Name = "My Inventory", Type = (short)FolderType.None } },
                Command = ["load", "iar", "Percy", "Shelley", "", Pw, Oracle.ArchiveName],
                InvPath = "",
                BuildArchive = (_, _) => Archive.Gzip(w =>
                {
                    w.WriteFile("archive.xml", Archive.Control());
                    w.WriteFile(
                        Archive.ItemFileAtRoot("Orphan", Ids.OldItem(c, 0)),
                        "<InventoryItem>" +
                        $"<ID>{Ids.OldItem(c, 0)}</ID>" +
                        "<Name>Orphan</Name>" +
                        $"<AssetID>{Ids.OldItem(c, 9)}</AssetID>" +
                        "<AssetType>24</AssetType>" +
                        "<InvType>1</InvType>" +
                        $"<CreatorUUID>{creator}</CreatorUUID>" +
                        "</InventoryItem>");
                }),
            });
        }

        // 16. additem-false: Part B's stub refuses the item; the load warns,
        // counts it anyway and records it as loaded.
        {
            int c = n++;
            UUID user = Ids.Account(c);
            UUID root = Ids.Folder(c, 0);
            string creator = user.ToString();
            cases.Add(new CaseSpec
            {
                Name = "additem-false",
                User = user,
                Accounts = [ new AccountSpec { Id = user, First = "Percy", Last = "Shelley", Password = Pw } ],
                Folders = { new FolderSpec { Id = root, Owner = user, Name = "My Inventory", Type = (short)FolderType.None } },
                Command = ["load", "iar", "Percy", "Shelley", "", Pw, Oracle.ArchiveName],
                InvPath = "",
                RefuseItems = { "Refused" },
                BuildArchive = (_, _) => Archive.Gzip(w =>
                {
                    w.WriteFile("archive.xml", Archive.Control());
                    w.WriteFile(
                        Archive.ItemFileAtRoot("Refused", Ids.OldItem(c, 0)),
                        Archive.ItemXml(Ids.OldItem(c, 0), "Refused", Ids.Asset(c, 0), creator));
                }),
            });
        }

        // 17. link-additem-false: the refused item is a link, so the warning
        // comes from the link pass and the count stays at the target.
        {
            int c = n++;
            UUID user = Ids.Account(c);
            UUID root = Ids.Folder(c, 0);
            string creator = user.ToString();
            cases.Add(new CaseSpec
            {
                Name = "link-additem-false",
                User = user,
                Accounts = [ new AccountSpec { Id = user, First = "Percy", Last = "Shelley", Password = Pw } ],
                Folders = { new FolderSpec { Id = root, Owner = user, Name = "My Inventory", Type = (short)FolderType.None } },
                Command = ["load", "iar", "Percy", "Shelley", "", Pw, Oracle.ArchiveName],
                InvPath = "",
                RefuseItems = { "Linky" },
                BuildArchive = (_, _) => Archive.Gzip(w =>
                {
                    w.WriteFile("archive.xml", Archive.Control());
                    w.WriteFile(
                        Archive.ItemFileAtRoot("Targety", Ids.OldItem(c, 0)),
                        Archive.ItemXml(Ids.OldItem(c, 0), "Targety", Ids.Asset(c, 0), creator));
                    w.WriteFile(
                        Archive.ItemFileAtRoot("Linky", Ids.OldItem(c, 1)),
                        "<InventoryItem>" +
                        $"<ID>{Ids.OldItem(c, 1)}</ID>" +
                        "<Name>Linky</Name>" +
                        $"<AssetID>{Ids.OldItem(c, 0)}</AssetID>" +
                        "<AssetType>24</AssetType>" +
                        "<InvType>1</InvType>" +
                        $"<CreatorUUID>{creator}</CreatorUUID>" +
                        "</InventoryItem>");
                }),
            });
        }

        // 18. assets-first: an assets/ member before any inventory/ member
        // throws the order check.
        {
            int c = n++;
            UUID user = Ids.Account(c);
            UUID root = Ids.Folder(c, 0);
            string creator = user.ToString();
            cases.Add(new CaseSpec
            {
                Name = "assets-first",
                User = user,
                Accounts = [ new AccountSpec { Id = user, First = "Percy", Last = "Shelley", Password = Pw } ],
                Folders = { new FolderSpec { Id = root, Owner = user, Name = "My Inventory", Type = (short)FolderType.None } },
                Command = ["load", "iar", "Percy", "Shelley", "", Pw, Oracle.ArchiveName],
                InvPath = "",
                BuildArchive = (_, _) => Archive.Gzip(w =>
                {
                    w.WriteFile("archive.xml", Archive.Control());
                    w.WriteFile(Archive.AssetMember(Ids.Asset(c, 0), "_texture.jp2"), new byte[] { 1 });
                    w.WriteFile(
                        Archive.ItemFileAtRoot("Late", Ids.OldItem(c, 0)),
                        Archive.ItemXml(Ids.OldItem(c, 0), "Late", Ids.Asset(c, 1), creator));
                }),
            });
        }

        // 19. inventory-after-assets: an inventory/ member after an assets/
        // member throws the other order check, with the first item placed.
        {
            int c = n++;
            UUID user = Ids.Account(c);
            UUID root = Ids.Folder(c, 0);
            string creator = user.ToString();
            cases.Add(new CaseSpec
            {
                Name = "inventory-after-assets",
                User = user,
                Accounts = [ new AccountSpec { Id = user, First = "Percy", Last = "Shelley", Password = Pw } ],
                Folders = { new FolderSpec { Id = root, Owner = user, Name = "My Inventory", Type = (short)FolderType.None } },
                Command = ["load", "iar", "Percy", "Shelley", "", Pw, Oracle.ArchiveName],
                InvPath = "",
                BuildArchive = (_, _) => Archive.Gzip(w =>
                {
                    w.WriteFile("archive.xml", Archive.Control());
                    w.WriteDir(Archive.Dir("Loot", Ids.SourceFolder(c, 1)));
                    w.WriteFile(
                        Archive.ItemFile(Archive.Dir("Loot", Ids.SourceFolder(c, 1)), "First", Ids.OldItem(c, 0)),
                        Archive.ItemXml(Ids.OldItem(c, 0), "First", Ids.Asset(c, 0), creator));
                    w.WriteFile(Archive.AssetMember(Ids.Asset(c, 1), "_nope.bin"), new byte[] { 1 });
                    w.WriteFile(
                        Archive.ItemFile(Archive.Dir("Loot", Ids.SourceFolder(c, 1)), "Second", Ids.OldItem(c, 1)),
                        Archive.ItemXml(Ids.OldItem(c, 1), "Second", Ids.Asset(c, 2), creator));
                }),
            });
        }

        // 20. asset-analysis-failures: the three ways an assets/ member fails
        // analysis, each with its notice, and the zero counter quirk.
        {
            int c = n++;
            UUID user = Ids.Account(c);
            UUID root = Ids.Folder(c, 0);
            string creator = user.ToString();
            string badUuid = new string('a', 33);
            cases.Add(new CaseSpec
            {
                Name = "asset-analysis-failures",
                User = user,
                Accounts = [ new AccountSpec { Id = user, First = "Percy", Last = "Shelley", Password = Pw } ],
                Folders = { new FolderSpec { Id = root, Owner = user, Name = "My Inventory", Type = (short)FolderType.None } },
                Command = ["load", "iar", "Percy", "Shelley", "", Pw, Oracle.ArchiveName],
                InvPath = "",
                BuildArchive = (_, _) => Archive.Gzip(w =>
                {
                    w.WriteFile("archive.xml", Archive.Control());
                    w.WriteFile(
                        Archive.ItemFileAtRoot("Keeper", Ids.OldItem(c, 0)),
                        Archive.ItemXml(Ids.OldItem(c, 0), "Keeper", Ids.Asset(c, 0), creator));
                    // No separator at position 32 or beyond.
                    w.WriteFile("assets/aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaa9object.xml", new byte[] { 1 });
                    // A known shape with an unknown extension.
                    w.WriteFile(Archive.AssetMember(Ids.Asset(c, 1), "_nope.bin"), new byte[] { 1 });
                    // A parseable extension over an unparseable uuid.
                    w.WriteFile($"assets/{badUuid}_texture.jp2", new byte[] { 1 });
                }),
            });
        }

        // 21. valid-assets-50: fifty assets that pass analysis, so the
        // counter's debug line fires at the multiple of fifty. None of the
        // fifty is an `_object.xml` member, so the pin's Part B would record
        // fifty stores and the port — which keeps only the member it rewrote —
        // would record none: Part B stays off and Part A alone pins the tally.
        {
            int c = n++;
            UUID user = Ids.Account(c);
            UUID root = Ids.Folder(c, 0);
            string creator = user.ToString();
            cases.Add(new CaseSpec
            {
                Name = "valid-assets-50",
                User = user,
                PartB = false,
                Accounts = [ new AccountSpec { Id = user, First = "Percy", Last = "Shelley", Password = Pw } ],
                Folders = { new FolderSpec { Id = root, Owner = user, Name = "My Inventory", Type = (short)FolderType.None } },
                Command = ["load", "iar", "Percy", "Shelley", "", Pw, Oracle.ArchiveName],
                InvPath = "",
                BuildArchive = (_, _) => Archive.Gzip(w =>
                {
                    w.WriteFile("archive.xml", Archive.Control());
                    w.WriteFile(
                        Archive.ItemFileAtRoot("Holder", Ids.OldItem(c, 0)),
                        Archive.ItemXml(Ids.OldItem(c, 0), "Holder", Ids.Asset(c, 0), creator));
                    for (int s = 0; s < 50; s++)
                        w.WriteFile(Archive.AssetMember(Ids.Asset(c, s + 1), "_texture.jp2"), new byte[] { (byte)s });
                }),
            });
        }

        // 22-26. the control file's failures: a major version past the pin's,
        // a wrong root element, a missing attribute, a non-integer and an
        // overflow. Each case takes its own index, for the shared scene.
        foreach ((string name, string control) in new (string Name, string Control)[]
        {
            ("control-major-2", Archive.Control("2", "0")),
            ("control-wrong-root", "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<foobar major_version=\"0\" minor_version=\"3\"/>\n"),
            ("control-missing-attr", "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<archive/>\n"),
            ("control-bad-int", Archive.Control("x", "3")),
            ("control-overflow", Archive.Control("99999999999", "3")),
        })
        {
            int c = n++;
            UUID user = Ids.Account(c);
            UUID root = Ids.Folder(c, 0);
            cases.Add(new CaseSpec
            {
                Name = name,
                User = user,
                Accounts = [ new AccountSpec { Id = user, First = "Percy", Last = "Shelley", Password = Pw } ],
                Folders = { new FolderSpec { Id = root, Owner = user, Name = "My Inventory", Type = (short)FolderType.None } },
                Command = ["load", "iar", "Percy", "Shelley", "", Pw, Oracle.ArchiveName],
                InvPath = "",
                BuildArchive = (_, _) => Archive.Gzip(w => w.WriteFile("archive.xml", control)),
            });
        }

        // 27. control-malformed: a truncated document, whose pin message
        // carries a line and a position the tree parse cannot reproduce.
        {
            int c = n++;
            UUID user = Ids.Account(c);
            UUID root = Ids.Folder(c, 0);
            cases.Add(new CaseSpec
            {
                Name = "control-malformed",
                Compare = "prefix",
                User = user,
                Accounts = [ new AccountSpec { Id = user, First = "Percy", Last = "Shelley", Password = Pw } ],
                Folders = { new FolderSpec { Id = root, Owner = user, Name = "My Inventory", Type = (short)FolderType.None } },
                Command = ["load", "iar", "Percy", "Shelley", "", Pw, Oracle.ArchiveName],
                InvPath = "",
                BuildArchive = (_, _) => Archive.Gzip(w =>
                    w.WriteFile("archive.xml", "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<archive major_version=\"0\"")),
            });
        }

        // 28. no-control: no control file at all, and the load succeeds: the
        // constructor sets the flag the order check reads.
        {
            int c = n++;
            UUID user = Ids.Account(c);
            UUID root = Ids.Folder(c, 0);
            string creator = user.ToString();
            cases.Add(new CaseSpec
            {
                Name = "no-control",
                User = user,
                Accounts = [ new AccountSpec { Id = user, First = "Percy", Last = "Shelley", Password = Pw } ],
                Folders = { new FolderSpec { Id = root, Owner = user, Name = "My Inventory", Type = (short)FolderType.None } },
                Command = ["load", "iar", "Percy", "Shelley", "", Pw, Oracle.ArchiveName],
                InvPath = "",
                BuildArchive = (_, _) => Archive.Gzip(w =>
                    w.WriteFile(
                        Archive.ItemFileAtRoot("Leaderless", Ids.OldItem(c, 0)),
                        Archive.ItemXml(Ids.OldItem(c, 0), "Leaderless", Ids.Asset(c, 0), creator))),
            });
        }

        // 29. empty-archive: a tar with no members at all.
        {
            int c = n++;
            UUID user = Ids.Account(c);
            UUID root = Ids.Folder(c, 0);
            cases.Add(new CaseSpec
            {
                Name = "empty-archive",
                User = user,
                Accounts = [ new AccountSpec { Id = user, First = "Percy", Last = "Shelley", Password = Pw } ],
                Folders = { new FolderSpec { Id = root, Owner = user, Name = "My Inventory", Type = (short)FolderType.None } },
                Command = ["load", "iar", "Percy", "Shelley", "", Pw, Oracle.ArchiveName],
                InvPath = "",
                BuildArchive = (_, _) => Archive.Gzip(_ => { }),
            });
        }

        // 30. bad-gzip: the stream is not gzip at all.
        {
            int c = n++;
            UUID user = Ids.Account(c);
            UUID root = Ids.Folder(c, 0);
            byte[] bytes = Encoding.ASCII.GetBytes("this is not a gzip stream at all");
            cases.Add(new CaseSpec
            {
                Name = "bad-gzip",
                User = user,
                Accounts = [ new AccountSpec { Id = user, First = "Percy", Last = "Shelley", Password = Pw } ],
                Folders = { new FolderSpec { Id = root, Owner = user, Name = "My Inventory", Type = (short)FolderType.None } },
                Command = ["load", "iar", "Percy", "Shelley", "", Pw, Oracle.ArchiveName],
                InvPath = "",
                BuildArchive = (_, _) => bytes,
            });
        }

        // 31. item-content-errors: per-element content failures keep their
        // defaults and the siblings continue; the untrimmed name and the
        // whitespace description pin the setters.
        {
            int c = n++;
            UUID user = Ids.Account(c);
            UUID root = Ids.Folder(c, 0);
            string creator = user.ToString();
            cases.Add(new CaseSpec
            {
                Name = "item-content-errors",
                User = user,
                Accounts = [ new AccountSpec { Id = user, First = "Percy", Last = "Shelley", Password = Pw } ],
                Folders = { new FolderSpec { Id = root, Owner = user, Name = "My Inventory", Type = (short)FolderType.None } },
                Command = ["load", "iar", "Percy", "Shelley", "", Pw, Oracle.ArchiveName],
                InvPath = "",
                BuildArchive = (_, _) => Archive.Gzip(w =>
                    w.WriteFile(
                        Archive.ItemFileAtRoot("Messy", Ids.OldItem(c, 0)),
                        "<InventoryItem>" +
                        $"<ID>{Ids.OldItem(c, 0)}</ID>" +
                        "<InvType>abc</InvType>" +
                        "<Name>  spaced  </Name>" +
                        "<Description>   </Description>" +
                        $"<AssetID>{Ids.Asset(c, 0)}</AssetID>" +
                        "<AssetType>1</AssetType>" +
                        "<SalePrice></SalePrice>" +
                        "<SaleType>7</SaleType>" +
                        "<CreationDate>2147483648</CreationDate>" +
                        "<Flags>-1</Flags>" +
                        $"<CreatorUUID>{creator}</CreatorUUID>" +
                        "</InventoryItem>")),
            });
        }

        // 32. item-structural: an element with child elements where text is
        // expected. The notice fires, the nested known element is processed,
        // the loop ends at that element's end and its siblings are dropped.
        {
            int c = n++;
            UUID user = Ids.Account(c);
            UUID root = Ids.Folder(c, 0);
            string creator = user.ToString();
            cases.Add(new CaseSpec
            {
                Name = "item-structural",
                User = user,
                Accounts = [ new AccountSpec { Id = user, First = "Percy", Last = "Shelley", Password = Pw } ],
                Folders = { new FolderSpec { Id = root, Owner = user, Name = "My Inventory", Type = (short)FolderType.None } },
                Command = ["load", "iar", "Percy", "Shelley", "", Pw, Oracle.ArchiveName],
                InvPath = "",
                BuildArchive = (_, _) => Archive.Gzip(w =>
                    w.WriteFile(
                        Archive.ItemFileAtRoot("Structural", Ids.OldItem(c, 0)),
                        "<InventoryItem>" +
                        $"<ID>{Ids.OldItem(c, 0)}</ID>" +
                        $"<AssetID>{Ids.Asset(c, 0)}</AssetID>" +
                        "<AssetType>1</AssetType>" +
                        $"<CreatorUUID>{creator}</CreatorUUID>" +
                        "<Name><SaleType>3</SaleType></Name>" +
                        "<Description>dropped</Description>" +
                        "</InventoryItem>")),
            });
        }

        // 33. item-ten-errors: the tenth parsing error aborts the loop with
        // its own notice, and the item still loads.
        {
            int c = n++;
            UUID user = Ids.Account(c);
            UUID root = Ids.Folder(c, 0);
            string creator = user.ToString();
            cases.Add(new CaseSpec
            {
                Name = "item-ten-errors",
                User = user,
                Accounts = [ new AccountSpec { Id = user, First = "Percy", Last = "Shelley", Password = Pw } ],
                Folders = { new FolderSpec { Id = root, Owner = user, Name = "My Inventory", Type = (short)FolderType.None } },
                Command = ["load", "iar", "Percy", "Shelley", "", Pw, Oracle.ArchiveName],
                InvPath = "",
                BuildArchive = (_, _) => Archive.Gzip(w =>
                {
                    var builder = new StringBuilder();
                    builder.Append("<InventoryItem>");
                    builder.Append($"<ID>{Ids.OldItem(c, 0)}</ID>");
                    builder.Append($"<AssetID>{Ids.Asset(c, 0)}</AssetID>");
                    builder.Append("<AssetType>1</AssetType>");
                    builder.Append($"<CreatorUUID>{creator}</CreatorUUID>");
                    for (int k = 0; k < 10; k++)
                        builder.Append("<InvType>abc</InvType>");
                    builder.Append("</InventoryItem>");
                    w.WriteFile(Archive.ItemFileAtRoot("Ten", Ids.OldItem(c, 0)), builder.ToString());
                }),
            });
        }

        // 34. item-truncated: the document ends mid-element. The pull parser
        // notices the end of the XML and the load fails on the truncated
        // document's own terms.
        {
            int c = n++;
            UUID user = Ids.Account(c);
            UUID root = Ids.Folder(c, 0);
            cases.Add(new CaseSpec
            {
                Name = "item-truncated",
                Compare = "prefix",
                User = user,
                Accounts = [ new AccountSpec { Id = user, First = "Percy", Last = "Shelley", Password = Pw } ],
                Folders = { new FolderSpec { Id = root, Owner = user, Name = "My Inventory", Type = (short)FolderType.None } },
                Command = ["load", "iar", "Percy", "Shelley", "", Pw, Oracle.ArchiveName],
                InvPath = "",
                BuildArchive = (_, _) => Archive.Gzip(w =>
                    w.WriteFile(Archive.ItemFileAtRoot("Trunc", Ids.OldItem(c, 0)),
                        "<InventoryItem><Name>abc")),
            });
        }

        // 35. item-wrong-root: the root element is not the one the reader
        // demands.
        {
            int c = n++;
            UUID user = Ids.Account(c);
            UUID root = Ids.Folder(c, 0);
            cases.Add(new CaseSpec
            {
                Name = "item-wrong-root",
                Compare = "prefix",
                User = user,
                Accounts = [ new AccountSpec { Id = user, First = "Percy", Last = "Shelley", Password = Pw } ],
                Folders = { new FolderSpec { Id = root, Owner = user, Name = "My Inventory", Type = (short)FolderType.None } },
                Command = ["load", "iar", "Percy", "Shelley", "", Pw, Oracle.ArchiveName],
                InvPath = "",
                BuildArchive = (_, _) => Archive.Gzip(w =>
                    w.WriteFile(Archive.ItemFileAtRoot("Wrong", Ids.OldItem(c, 0)),
                        $"<NotAnItem><ID>{Ids.OldItem(c, 0)}</ID></NotAnItem>")),
            });
        }

        // 36. escaped-names: the archive path escapes the ampersand and the
        // slash; the item's own name carries an XML entity and a raw slash.
        {
            int c = n++;
            UUID user = Ids.Account(c);
            UUID root = Ids.Folder(c, 0);
            string creator = user.ToString();
            var sourceShop = Ids.SourceFolder(c, 1);
            cases.Add(new CaseSpec
            {
                Name = "escaped-names",
                User = user,
                Accounts = [ new AccountSpec { Id = user, First = "Percy", Last = "Shelley", Password = Pw } ],
                Folders = { new FolderSpec { Id = root, Owner = user, Name = "My Inventory", Type = (short)FolderType.None } },
                Command = ["load", "iar", "Percy", "Shelley", "", Pw, Oracle.ArchiveName],
                InvPath = "",
                BuildArchive = (_, _) => Archive.Gzip(w =>
                {
                    w.WriteFile("archive.xml", Archive.Control());
                    string shopDir = Archive.Dir("R&D/Shop", sourceShop);
                    w.WriteDir(shopDir);
                    w.WriteFile(
                        Archive.ItemFile(shopDir, "A & B", Ids.OldItem(c, 0)),
                        Archive.ItemXml(Ids.OldItem(c, 0), "A &amp; B", Ids.Asset(c, 0), creator));
                    w.WriteFile(
                        Archive.ItemFile(shopDir, "slash/name", Ids.OldItem(c, 1)),
                        Archive.ItemXml(Ids.OldItem(c, 1), "slash/name", Ids.Asset(c, 1), creator));
                }),
            });
        }

        // 37. realistic-plain: the module saves a seeded tree of its own and
        // the load places the mirror into a second user's inventory.
        {
            int c = n++;
            UUID source = Ids.Account(c, 0);
            UUID target = Ids.Account(c, 1);
            UUID sourceRoot = Ids.Folder(c, 0);
            UUID targetRoot = Ids.Folder(c, 1);
            UUID sourceLoot = Ids.Folder(c, 2);
            UUID sourceOutfits = Ids.Folder(c, 3);
            cases.Add(new CaseSpec
            {
                Name = "realistic-plain",
                User = target,
                Accounts =
                [
                    new AccountSpec { Id = source, First = "Percy", Last = "Shelley", Password = "pw-a" },
                    new AccountSpec { Id = target, First = "Bea", Last = "Bo", Password = "pw-b" },
                ],
                Folders =
                {
                    new FolderSpec { Id = sourceRoot, Owner = source, Name = "My Inventory", Type = (short)FolderType.None },
                    new FolderSpec { Id = sourceLoot, Owner = source, Name = "Loot", Parent = sourceRoot },
                    new FolderSpec { Id = sourceOutfits, Owner = source, Name = "My Outfits", Type = (short)FolderType.MyOutfits, Parent = sourceRoot },
                    new FolderSpec { Id = targetRoot, Owner = target, Name = "My Inventory", Type = (short)FolderType.None },
                },
                Items =
                {
                    RealisticItem(c, 0, sourceLoot, source, "Sword"),
                    RealisticItem(c, 1, sourceRoot, source, "Note"),
                    RealisticItem(c, 2, sourceOutfits, source, "Outfit"),
                },
                Command = ["load", "iar", "Bea", "Bo", "", "pw-b", Oracle.ArchiveName],
                InvPath = "",
                BuildArchive = (o, spec) => o.SaveTree(spec, source),
            });
        }

        // 38. realistic-merge-after: the same archive, loaded plainly once
        // (unrecorded) and then merged into a tree seeded with the same
        // names: the merge resolves to the seeded folders, first in
        // insertion order.
        {
            int c = n++;
            UUID source = Ids.Account(c, 0);
            UUID target = Ids.Account(c, 1);
            UUID sourceRoot = Ids.Folder(c, 0);
            UUID targetRoot = Ids.Folder(c, 1);
            UUID sourceLoot = Ids.Folder(c, 2);
            UUID sourceOutfits = Ids.Folder(c, 3);
            UUID mirrorLoot = Ids.Folder(c, 4);
            UUID mirrorOutfits = Ids.Folder(c, 5);
            cases.Add(new CaseSpec
            {
                Name = "realistic-merge-after",
                User = target,
                Accounts =
                [
                    new AccountSpec { Id = source, First = "Percy", Last = "Shelley", Password = "pw-a" },
                    new AccountSpec { Id = target, First = "Bea", Last = "Bo", Password = "pw-b" },
                ],
                Folders =
                {
                    new FolderSpec { Id = sourceRoot, Owner = source, Name = "My Inventory", Type = (short)FolderType.None },
                    new FolderSpec { Id = sourceLoot, Owner = source, Name = "Loot", Parent = sourceRoot },
                    new FolderSpec { Id = sourceOutfits, Owner = source, Name = "My Outfits", Type = (short)FolderType.MyOutfits, Parent = sourceRoot },
                    new FolderSpec { Id = targetRoot, Owner = target, Name = "My Inventory", Type = (short)FolderType.None },
                    new FolderSpec { Id = mirrorLoot, Owner = target, Name = "Loot", Parent = targetRoot },
                    new FolderSpec { Id = mirrorOutfits, Owner = target, Name = "My Outfits", Type = (short)FolderType.MyOutfits, Parent = targetRoot },
                },
                Items =
                {
                    RealisticItem(c, 0, sourceLoot, source, "Sword"),
                    RealisticItem(c, 1, sourceRoot, source, "Note"),
                    RealisticItem(c, 2, sourceOutfits, source, "Outfit"),
                },
                Command = ["load", "iar", "--merge", "Bea", "Bo", "", "pw-b", Oracle.ArchiveName],
                InvPath = "",
                Merge = true,
                PreRuns = { new[] { "load", "iar", "Bea", "Bo", "", "pw-b", Oracle.ArchiveName } },
                BuildArchive = (o, spec) => o.SaveTree(spec, source),
            });
        }

        // 39. usage: the line is too short.
        {
            int c = n++;
            UUID user = Ids.Account(c);
            UUID root = Ids.Folder(c, 0);
            cases.Add(new CaseSpec
            {
                Name = "usage",
                User = user,
                PartB = false,
                Accounts = [ new AccountSpec { Id = user, First = "Percy", Last = "Shelley", Password = Pw } ],
                Folders = { new FolderSpec { Id = root, Owner = user, Name = "My Inventory", Type = (short)FolderType.None } },
                Command = ["load", "iar", "Percy", "Shelley"],
                BuildArchive = (_, _) => Array.Empty<byte>(),
            });
        }

        // 40. option-exception: an unregistered bundle character leaves the
        // handler as OptionException.
        {
            int c = n++;
            UUID user = Ids.Account(c);
            UUID root = Ids.Folder(c, 0);
            cases.Add(new CaseSpec
            {
                Name = "option-exception",
                User = user,
                PartB = false,
                Accounts = [ new AccountSpec { Id = user, First = "Percy", Last = "Shelley", Password = Pw } ],
                Folders = { new FolderSpec { Id = root, Owner = user, Name = "My Inventory", Type = (short)FolderType.None } },
                Command = ["load", "iar", "-mq", "Percy", "Shelley", "", Pw],
                BuildArchive = (_, _) => Array.Empty<byte>(),
            });
        }

        // 41. default-path-bad-password: the line names no archive, so the
        // default path appears in the log, and the password fails before any
        // file is opened.
        {
            int c = n++;
            UUID user = Ids.Account(c);
            UUID root = Ids.Folder(c, 0);
            cases.Add(new CaseSpec
            {
                Name = "default-path-bad-password",
                User = user,
                PartB = false,
                Accounts = [ new AccountSpec { Id = user, First = "Percy", Last = "Shelley", Password = "right" } ],
                Folders = { new FolderSpec { Id = root, Owner = user, Name = "My Inventory", Type = (short)FolderType.None } },
                Command = ["load", "iar", "Percy", "Shelley", "", "wrong"],
                BuildArchive = (_, _) => Array.Empty<byte>(),
            });
        }

        // 42–51. The option surface: every merge spelling the port's model
        // answers from its runtime probe, plus the two lines where a trailing
        // dash clears the flag again. Each drives the real handler, so the
        // fixture pins the pin's NDesk answers and the replay compares the
        // port against them. The merge state shows in the recorded tree: a
        // merge resolves the seeded Loot by name and places the item inside,
        // a plain load places a second Loot beside it.
        foreach ((string[] command, string name, bool merge) in new (string[], string, bool)[]
        {
            (["load", "iar", "/merge", "Percy", "Shelley", "", Pw, Oracle.ArchiveName], "merge-slash", true),
            (["load", "iar", "-merge", "Percy", "Shelley", "", Pw, Oracle.ArchiveName], "merge-dash-long", true),
            (["load", "iar", "--merge=1", "Percy", "Shelley", "", Pw, Oracle.ArchiveName], "merge-long-equals", true),
            (["load", "iar", "--merge=", "Percy", "Shelley", "", Pw, Oracle.ArchiveName], "merge-long-equals-empty", true),
            (["load", "iar", "-m=1", "Percy", "Shelley", "", Pw, Oracle.ArchiveName], "merge-short-equals", true),
            (["load", "iar", "--merge+", "Percy", "Shelley", "", Pw, Oracle.ArchiveName], "merge-long-plus", true),
            (["load", "iar", "-m+", "Percy", "Shelley", "", Pw, Oracle.ArchiveName], "merge-short-plus", true),
            (["load", "iar", "-mm", "Percy", "Shelley", "", Pw, Oracle.ArchiveName], "merge-short-twice", true),
            (["load", "iar", "--merge", "--merge-", "Percy", "Shelley", "", Pw, Oracle.ArchiveName], "merge-cleared-long", false),
            (["load", "iar", "-m", "-m-", "Percy", "Shelley", "", Pw, Oracle.ArchiveName], "merge-cleared-short", false),
        })
        {
            int c = n++;
            UUID user = Ids.Account(c);
            UUID root = Ids.Folder(c, 0);
            UUID loot = Ids.Folder(c, 1);
            string creator = user.ToString();
            UUID sourceLoot = Ids.SourceFolder(c, 1);
            byte[] archive = Archive.Gzip(w =>
            {
                w.WriteFile("archive.xml", Archive.Control());
                w.WriteDir(Archive.Dir("Loot", sourceLoot));
                w.WriteFile(
                    Archive.ItemFile(Archive.Dir("Loot", sourceLoot), "MergeItem", Ids.OldItem(c, 0)),
                    Archive.ItemXml(Ids.OldItem(c, 0), "MergeItem", Ids.Asset(c, 0), creator));
            });
            cases.Add(new CaseSpec
            {
                Name = name,
                User = user,
                Accounts = [ new AccountSpec { Id = user, First = "Percy", Last = "Shelley", Password = Pw } ],
                Folders =
                {
                    new FolderSpec { Id = root, Owner = user, Name = "My Inventory", Type = (short)FolderType.None },
                    new FolderSpec { Id = loot, Owner = user, Name = "Loot", Parent = root },
                },
                Command = command,
                InvPath = "",
                Merge = merge,
                BuildArchive = (_, _) => archive,
            });
        }

        // 52–53. Bundles whose second character is unregistered leave the
        // handler as OptionException whatever follows the bundle character.
        foreach ((string[] command, string name) in new (string[], string)[]
        {
            (["load", "iar", "-m1", "Percy", "Shelley", "", Pw], "merge-bundle-digit"),
            (["load", "iar", "-m-1", "Percy", "Shelley", "", Pw], "merge-bundle-dash-digit"),
        })
        {
            int c = n++;
            UUID user = Ids.Account(c);
            UUID root = Ids.Folder(c, 0);
            cases.Add(new CaseSpec
            {
                Name = name,
                User = user,
                PartB = false,
                Accounts = [ new AccountSpec { Id = user, First = "Percy", Last = "Shelley", Password = Pw } ],
                Folders = { new FolderSpec { Id = root, Owner = user, Name = "My Inventory", Type = (short)FolderType.None } },
                Command = command,
                BuildArchive = (_, _) => Array.Empty<byte>(),
            });
        }

        // 54–57. Tokens the option parser leaves positional: the token becomes
        // the first name, the lookup fails, and the console's overload of
        // DearchiveInventory logs nothing beyond GetUserInfo's own line.
        foreach ((string[] command, string name) in new (string[], string)[]
        {
            (["load", "iar", "-qm", "First", "Last", "inv", Pw], "positional-unknown-bundle"),
            (["load", "iar", "--Merge", "First", "Last", "inv", Pw], "positional-case-matter"),
            (["load", "iar", "--", "--merge", "First", "Last", "inv", Pw], "positional-double-dash"),
            (["load", "iar", "-", "First", "Last", "inv", Pw], "positional-bare-dash"),
        })
        {
            int c = n++;
            UUID user = Ids.Account(c);
            UUID root = Ids.Folder(c, 0);
            cases.Add(new CaseSpec
            {
                Name = name,
                User = user,
                PartB = false,
                Accounts = [ new AccountSpec { Id = user, First = "Percy", Last = "Shelley", Password = Pw } ],
                Folders = { new FolderSpec { Id = root, Owner = user, Name = "My Inventory", Type = (short)FolderType.None } },
                Command = command,
                BuildArchive = (_, _) => Array.Empty<byte>(),
            });
        }

        // 58. asset-extensions: one assets/ member per extension the pin's
        // table knows, except _object.xml, whose member data the pin
        // deserializes, rewrites and stores (TB164's territory, Q686). None of
        // the twenty-one is an object member, so the pin's Part B would record
        // twenty-one stores and the port — which keeps only the member it
        // rewrote — would record none: Part B stays off and Part A alone pins
        // the tally line, that every listed extension is recognised, and a
        // dropped or mistyped key in the port's table would turn one member
        // into an unknown-extension error and change the tally.
        {
            int c = n++;
            UUID user = Ids.Account(c);
            UUID root = Ids.Folder(c, 0);
            cases.Add(new CaseSpec
            {
                Name = "asset-extensions",
                User = user,
                PartB = false,
                Accounts = [ new AccountSpec { Id = user, First = "Percy", Last = "Shelley", Password = Pw } ],
                Folders = { new FolderSpec { Id = root, Owner = user, Name = "My Inventory", Type = (short)FolderType.None } },
                Command = ["load", "iar", "Percy", "Shelley", "", Pw, Oracle.ArchiveName],
                InvPath = "",
                BuildArchive = (_, _) => Archive.Gzip(w =>
                {
                    w.WriteFile("archive.xml", Archive.Control());
                    // The order checks need an inventory/ member before any
                    // assets/ member; the directory also lands in the tree.
                    w.WriteDir(Archive.Dir("Extensions", Ids.SourceFolder(c, 0)));
                    string[] extensions =
                    [
                        "_animation.bvh", "_bodypart.txt", "_callingcard.txt",
                        "_clothing.txt", "_folder.txt", "_gesture.txt", "_image.jpg",
                        "_image.tga", "_landmark.txt", "_bytecode.lso", "_script.lsl",
                        "_mesh.llmesh", "_notecard.txt", "_simstate.bin", "_sound.ogg",
                        "_sound.wav", "_texture.jp2", "_texture.tga", "_material.xml",
                        "_settings.bin", "_prmat.dat",
                    ];
                    for (int s = 0; s < extensions.Length; s++)
                        w.WriteFile(Archive.AssetMember(Ids.Asset(c, s), extensions[s]), new byte[] { 1 });
                }),
            });
        }

        // 59. item-ten-structural: the tenth failure is a structural one at
        // the top level. The pin's reader breaks on the failed element's
        // start tag, the caller's final ReadEndElement throws, and the load
        // fails; the summary and the event carry the XmlException's line and
        // position, which the compare drops.
        {
            int c = n++;
            UUID user = Ids.Account(c);
            UUID root = Ids.Folder(c, 0);
            string creator = user.ToString();
            cases.Add(new CaseSpec
            {
                Name = "item-ten-structural",
                Compare = "prefix",
                User = user,
                Accounts = [ new AccountSpec { Id = user, First = "Percy", Last = "Shelley", Password = Pw } ],
                Folders = { new FolderSpec { Id = root, Owner = user, Name = "My Inventory", Type = (short)FolderType.None } },
                Command = ["load", "iar", "Percy", "Shelley", "", Pw, Oracle.ArchiveName],
                InvPath = "",
                BuildArchive = (_, _) => Archive.Gzip(w =>
                {
                    var builder = new StringBuilder();
                    builder.Append("<InventoryItem>");
                    builder.Append($"<ID>{Ids.OldItem(c, 0)}</ID>");
                    builder.Append($"<AssetID>{Ids.Asset(c, 0)}</AssetID>");
                    builder.Append("<AssetType>1</AssetType>");
                    builder.Append($"<CreatorUUID>{creator}</CreatorUUID>");
                    for (int k = 0; k < 9; k++)
                        builder.Append("<InvType>abc</InvType>");
                    builder.Append("<Name><SaleType>3</SaleType></Name>");
                    builder.Append("</InventoryItem>");
                    w.WriteFile(Archive.ItemFileAtRoot("TenStructural", Ids.OldItem(c, 0)), builder.ToString());
                }),
            });
        }

        // 60. item-nested-ten-content: the tenth failure is a content one
        // reached inside a structurally failed element. The nested
        // processor consumes its element before it throws, the reader sits
        // at the outer element's end when the loop breaks, the final
        // ReadEndElement runs, and the partial item still loads.
        {
            int c = n++;
            UUID user = Ids.Account(c);
            UUID root = Ids.Folder(c, 0);
            string creator = user.ToString();
            cases.Add(new CaseSpec
            {
                Name = "item-nested-ten-content",
                User = user,
                Accounts = [ new AccountSpec { Id = user, First = "Percy", Last = "Shelley", Password = Pw } ],
                Folders = { new FolderSpec { Id = root, Owner = user, Name = "My Inventory", Type = (short)FolderType.None } },
                Command = ["load", "iar", "Percy", "Shelley", "", Pw, Oracle.ArchiveName],
                InvPath = "",
                BuildArchive = (_, _) => Archive.Gzip(w =>
                {
                    var builder = new StringBuilder();
                    builder.Append("<InventoryItem>");
                    builder.Append($"<ID>{Ids.OldItem(c, 0)}</ID>");
                    builder.Append($"<AssetID>{Ids.Asset(c, 0)}</AssetID>");
                    builder.Append("<AssetType>1</AssetType>");
                    builder.Append($"<CreatorUUID>{creator}</CreatorUUID>");
                    for (int k = 0; k < 8; k++)
                        builder.Append("<InvType>abc</InvType>");
                    builder.Append("<Name><InvType>abc</InvType></Name>");
                    builder.Append("</InventoryItem>");
                    w.WriteFile(Archive.ItemFileAtRoot("NestedTenContent", Ids.OldItem(c, 0)), builder.ToString());
                }),
            });
        }

        // 61. item-nested-ten-structural: the tenth failure is a structural
        // one reached inside a structurally failed element. The reader breaks
        // on that element's start tag, the final ReadEndElement throws, and
        // the load fails.
        {
            int c = n++;
            UUID user = Ids.Account(c);
            UUID root = Ids.Folder(c, 0);
            string creator = user.ToString();
            cases.Add(new CaseSpec
            {
                Name = "item-nested-ten-structural",
                Compare = "prefix",
                User = user,
                Accounts = [ new AccountSpec { Id = user, First = "Percy", Last = "Shelley", Password = Pw } ],
                Folders = { new FolderSpec { Id = root, Owner = user, Name = "My Inventory", Type = (short)FolderType.None } },
                Command = ["load", "iar", "Percy", "Shelley", "", Pw, Oracle.ArchiveName],
                InvPath = "",
                BuildArchive = (_, _) => Archive.Gzip(w =>
                {
                    var builder = new StringBuilder();
                    builder.Append("<InventoryItem>");
                    builder.Append($"<ID>{Ids.OldItem(c, 0)}</ID>");
                    builder.Append($"<AssetID>{Ids.Asset(c, 0)}</AssetID>");
                    builder.Append("<AssetType>1</AssetType>");
                    builder.Append($"<CreatorUUID>{creator}</CreatorUUID>");
                    for (int k = 0; k < 8; k++)
                        builder.Append("<InvType>abc</InvType>");
                    builder.Append("<Name><Description><Foo>bar</Foo></Description></Name>");
                    builder.Append("</InventoryItem>");
                    w.WriteFile(Archive.ItemFileAtRoot("NestedTenStructural", Ids.OldItem(c, 0)), builder.ToString());
                }),
            });
        }

        // 62. inv-path-whitespace: an inventory path of one space is not the
        // raw-empty path the pin answers with the start folder. The pin
        // checks the raw length first, then trims and compares against the
        // delimiter, so a whitespace-only path falls through to the
        // component match on the empty name and finds nothing.
        {
            int c = n++;
            UUID user = Ids.Account(c);
            UUID root = Ids.Folder(c, 0);
            cases.Add(new CaseSpec
            {
                Name = "inv-path-whitespace",
                User = user,
                Accounts = [ new AccountSpec { Id = user, First = "Percy", Last = "Shelley", Password = Pw } ],
                Folders = { new FolderSpec { Id = root, Owner = user, Name = "My Inventory", Type = (short)FolderType.None } },
                Command = ["load", "iar", "Percy", "Shelley", " ", Pw, Oracle.ArchiveName],
                InvPath = " ",
                BuildArchive = (_, _) => Archive.Gzip(w =>
                {
                    w.WriteFile("archive.xml", Archive.Control());
                }),
            });
        }

        // 63–64. The bundle walk covers the separator and the inline value:
        // NDesk's Parse calls ParseBundledValue(f, n + s + v), so `-mm=1`
        // walks `mm=1` and the `=` is the unregistered character, and
        // `-mm:x` walks `mm:x` and its `:` is. Both leave the handler as
        // OptionException and load nothing. `-m=1` merges because the
        // registered name matches before the walk; case 46 pins that form
        // and the port's unit tests pin `-m:1`. These two are the lines a
        // name-only walk would wrongly accept as a merge load.
        foreach ((string[] command, string name) in new (string[], string)[]
        {
            (["load", "iar", "-mm=1", "Percy", "Shelley", "", Pw], "merge-bundle-equals"),
            (["load", "iar", "-mm:x", "Percy", "Shelley", "", Pw], "merge-bundle-colon"),
        })
        {
            int c = n++;
            UUID user = Ids.Account(c);
            UUID root = Ids.Folder(c, 0);
            cases.Add(new CaseSpec
            {
                Name = name,
                User = user,
                PartB = false,
                Accounts = [ new AccountSpec { Id = user, First = "Percy", Last = "Shelley", Password = Pw } ],
                Folders = { new FolderSpec { Id = root, Owner = user, Name = "My Inventory", Type = (short)FolderType.None } },
                Command = command,
                BuildArchive = (_, _) => Array.Empty<byte>(),
            });
        }

        // 65–69. Q683: the load path as a URI, and the owner present. The
        // file-uri case loads the archive through the pin's file branch and
        // the http case fetches the same bytes from the recorded listener,
        // so both record the tree, the loaded nodes and the logs of a plain
        // load with the URI in the "Loading archive" line; the 404 case
        // records the exception that leaves the handler when the fetch
        // fails, with nothing placed and no event. The two push cases seat
        // the owner as a full agent and as a child agent, and record the
        // SendBulkUpdateInventory calls UpdateClientWithLoadedNodes makes.
        foreach ((string name, Func<Oracle, string> loadPath, bool partB, string presence) in new (string, Func<Oracle, string>, bool, string)[]
        {
            ("uri-file-load", o => "file://" + Path.Combine(o.ScratchDir, Oracle.ArchiveName), true, "none"),
            ("uri-http-load", o => o.Origin + "/case", true, "none"),
            ("uri-http-404", o => o.Origin + "/404", false, "none"),
            ("push-present", null, true, "plain"),
            ("push-child", null, true, "child"),
        })
        {
            int c = n++;
            UUID user = Ids.Account(c);
            UUID root = Ids.Folder(c, 0);
            string creator = user.ToString();
            var loot = Ids.SourceFolder(c, 1);
            byte[] archive = Archive.Gzip(w =>
            {
                w.WriteFile("archive.xml", Archive.Control());
                w.WriteDir(Archive.Dir("Loot", loot));
                w.WriteFile(
                    Archive.ItemFile(Archive.Dir("Loot", loot), "Potion", Ids.OldItem(c, 1)),
                    Archive.ItemXml(Ids.OldItem(c, 1), "Potion", Ids.Asset(c, 1), creator));
                w.WriteFile(
                    Archive.ItemFile(Archive.Dir("Loot", loot), "Sword", Ids.OldItem(c, 2)),
                    Archive.ItemXml(Ids.OldItem(c, 2), "Sword", Ids.Asset(c, 2), creator));
            });
            cases.Add(new CaseSpec
            {
                Name = name,
                User = user,
                PartB = partB,
                Presence = presence,
                Accounts = [ new AccountSpec { Id = user, First = "Percy", Last = "Shelley", Password = Pw } ],
                Folders = { new FolderSpec { Id = root, Owner = user, Name = "My Inventory", Type = (short)FolderType.None } },
                Command = ["load", "iar", "Percy", "Shelley", "", Pw, Oracle.ArchiveName],
                LoadPath = loadPath,
                InvPath = "",
                BuildArchive = (_, _) => archive,
            });
        }

        // ---- Q686: the object-asset rewrite (P5.69, TB164) ----
        //
        // Each case carries one `_object.xml` member and the inventory items
        // that fill `m_creatorIdForAssetId` (482). The part's owner, creator,
        // group and last owner are four different ids and its task item carries
        // an asset id of its own, so a rewrite that took the wrong key, rewrote
        // the group, touched the last owner or called a user-management service
        // cannot hide behind an equal default. The last shape's member is a
        // coalesced document — two groups through the pin's own coalesced
        // serializer — which is the IAR path's coalesced branch measured end
        // to end: the modifier must visit every group, and the stored document
        // is `ModifySerializedObject`'s `ToXml(coa)` re-serialization (422-428,
        // the coalesced branch at 425) rather than one group's original form.
        foreach (ObjectShape shape in ObjectShapes())
        {
            string name = shape.Label;
            int c = n++;
            UUID user = Ids.Account(c);
            UUID root = Ids.Folder(c, 0);
            UUID loot = Ids.SourceFolder(c, 0);
            UUID objectAsset = Ids.Asset(c, 1);
            UUID taskAsset = Ids.Asset(c, 2);
            UUID partId = Ids.OldItem(c, 3);
            UUID itemId = Ids.OldItem(c, 9);
            // The ids the archived document carries: a stranger who is neither
            // the loading user nor the creator the map would supply.
            UUID stranger = Ids.Account(c, 5);
            UUID lastOwner = Ids.Account(c, 6);
            UUID group = Ids.Account(c, 7);
            // The account the map supplies for an OSPA creator text. The value
            // the rewrite assigns has to be neither the loading user nor the
            // document's own stranger, or "creator = owner" would pass.
            UUID mapped = Ids.Account(c, 8);
            byte[] archive = Archive.Gzip(w =>
            {
                w.WriteFile("archive.xml", Archive.Control());
                w.WriteDir(Archive.Dir("Loot", loot));
                foreach ((string itemName, UUID assetId, string creator) in shape.Items(objectAsset, taskAsset, user, shape.CreatorText))
                {
                    w.WriteFile(
                        Archive.ItemFile(Archive.Dir("Loot", loot), itemName, Ids.OldItem(c, shape.Slot)),
                        Archive.ItemXml(Ids.OldItem(c, shape.Slot), itemName, assetId, creator, shape.ItemExtra));
                }
                string xml = shape.MemberText
                    ?? (shape.Coalesced
                        ? CoalescedXml(c, partId, itemId, taskAsset, stranger, lastOwner, group, shape)
                        : ObjectXml(partId, itemId, taskAsset, stranger, lastOwner, group, shape));
                if (shape.ScriptState)
                    xml = WithScriptStates(xml, itemId);
                w.WriteFile(
                    Archive.AssetMember(objectAsset, "_object.xml"),
                    shape.Malformed ? "not-xml"u8.ToArray() : OpenMetaverse.Utils.StringToBytes(xml));
            });
            cases.Add(new CaseSpec
            {
                Name = name,
                User = user,
                Accounts =
                [
                    new AccountSpec { Id = user, First = "Percy", Last = "Shelley", Password = Pw },
                    // Resolved by the five shapes whose creator text is an OSPA;
                    // `object-zero-creator` carries a creator text that is not
                    // one and a CreatorData of its own, so the resolver answers
                    // the zero id and the load keeps it (445-461).
                    new AccountSpec { Id = mapped, First = "Mapped", Last = "Creator", Password = Pw },
                ],
                Folders = { new FolderSpec { Id = root, Owner = user, Name = "My Inventory", Type = (short)FolderType.None } },
                Command = ["load", "iar", "Percy", "Shelley", "", Pw, Oracle.ArchiveName],
                InvPath = "",
                BuildArchive = (_, _) => archive,
            });
        }

        return cases;
    }

    // The OSPA text the five resolvable shapes carry. `ResolveOspa` (110-141)
    // needs the `ospa:` prefix and an `n=` tuple, and `ResolveOspaName`
    // (162-186) answers the seeded account's PrincipalID, so the value the
    // load records for the asset id (482) is that account and not the user
    // loading the archive.
    const string CreatorOspa = "ospa:n=Mapped Creator";

    /// One object-asset shape: the inventory items that fill the creator map,
    /// and the flags that decide what the member's document carries.
    ///
    /// `CreatorText` is the inventory item's `<CreatorUUID>` and `ItemExtra`
    /// its remaining elements; together they decide what `m_creatorIdForAssetId`
    /// holds, which is the value the rewrite at 542 and 548 assigns.
    sealed record ObjectShape(
        string Label,
        int Slot,
        bool Malformed,
        bool ScriptState,
        bool PartCreatorData,
        bool ItemCreatorData,
        string CreatorText,
        string ItemExtra,
        Func<UUID, UUID, UUID, string, (string, UUID, string)[]> Items,
        // The member text for the shapes whose member is not a document the
        // pin's writer produces, and null for the ones that are.
        string MemberText = null,
        // The member is a coalesced document — two groups through the pin's
        // own `CoalescedSceneObjectsSerializer.ToXml` — rather than one
        // group's `ToOriginalXmlFormat` document.
        bool Coalesced = false);

    static List<ObjectShape> ObjectShapes()
    {
        return
        [
            // The object's own asset id is in the map and no CreatorData is
            // carried: the part's owner takes the loading user and its creator
            // takes the map's value, two different ids, and the task item's
            // asset id is a different one the map does not hold.
            new("object-rewrite", 1, false, false, false, false, CreatorOspa, "",
                (objectAsset, taskAsset, user, creator) =>
                [
                    ("Holder", objectAsset, creator),
                ]),
            // The object's own asset id is NOT in the map but the task item's
            // is. This is the case that tells the two guards apart: 542 tests
            // the hoisted `doCreatorID` for the part's asset id and 548 tests
            // each item's own, so a rewrite that used one key for both would
            // change the part's creator here or leave the item's alone.
            new("object-item-key", 2, false, false, false, false, CreatorOspa, "",
                (objectAsset, taskAsset, user, creator) =>
                [
                    ("Holder", taskAsset, creator),
                ]),
            // Both keys are in the map and the document carries a CreatorData
            // on the part and on the item: `IsNullOrEmpty` is false at 542 and
            // 548, so neither creator is rewritten and both owners are.
            new("object-creator-data", 3, false, false, true, true, CreatorOspa, "",
                (objectAsset, taskAsset, user, creator) =>
                [
                    ("Holder", objectAsset, creator),
                    ("Script", taskAsset, creator),
                ]),
            // The creator text is not an OSPA and not a UUID, and the item
            // carries a CreatorData, so 458's `else if` is false and the text
            // survives into `CreatorIdAsUuid`, whose `TryParse` fails and
            // leaves the zero id (InventoryItemBase 95-103). The map therefore
            // holds the zero id: the guard at 542 and 548 is a key test and not
            // a value test, so the rewrite assigns the zero id and a port that
            // skipped a zero value would leave the stranger's.
            new("object-zero-creator", 4, false, false, false, false, "not-a-uuid",
                "<CreatorData>url</CreatorData>",
                (objectAsset, taskAsset, user, creator) =>
                [
                    ("Holder", objectAsset, creator),
                ]),
            // The member's document carries the `GroupScriptStates` block a
            // save from a live scene writes. `GetScriptStates` answers nothing
            // for a group whose `ParentGroup.Scene` is null (1952-1953), so
            // `SaveScriptedState` writes no wrapper and the stored document has
            // none: TB164's drop.
            new("object-script-state", 5, false, true, false, false, CreatorOspa, "",
                (objectAsset, taskAsset, user, creator) =>
                [
                    ("Holder", objectAsset, creator),
                ]),
            // A member that will not parse: `FromOriginalXmlFormat` catches,
            // logs its two lines and answers null, `ModifySerializedObject`
            // logs the abort, and the member counts as a failed restore with
            // nothing stored.
            new("object-malformed", 6, true, false, false, false, CreatorOspa, "",
                (objectAsset, taskAsset, user, creator) =>
                [
                    ("Holder", objectAsset, creator),
                ]),
            // The same failure with a member past `Util.LogFailedXML`'s cut, so
            // the recorded line pins the length the pin quotes and the text it
            // shows. `object-malformed`'s seven bytes take the other branch of
            // `length > 250` and never reach the ellipsis.
            new("object-failed-xml", 7, false, false, false, false, CreatorOspa, "",
                (objectAsset, taskAsset, user, creator) =>
                [
                    ("Holder", objectAsset, creator),
                ],
                MemberText: CutProbeMember()),
            // A well-formed document whose root is not a scene object, which is
            // the one refusal the two recorded failures above do not reach: here
            // `TryFromXml` answers false at its root-name check (133–140) and
            // logs nothing, and `FromOriginalXmlFormat`'s reader throws inside
            // `Xml2ToSOP`'s `ReadStartElement("SceneObjectPart")` (2052) rather
            // than at a syntax error, so the catch at 67–72 is what logs. The
            // three lines and the empty store are the measurement of that, and
            // they are the lines the port answers `ObjectRead::Unreadable` with.
            new("object-wrong-root", 10, false, false, false, false, CreatorOspa, "",
                (objectAsset, taskAsset, user, creator) =>
                [
                    ("Holder", objectAsset, creator),
                ],
                MemberText: "<NotASceneObject><Child>text</Child></NotASceneObject>"),
            // A root the reader has closed with elements after it, which is not
            // a well-formed document, and one element nested past the port's
            // 64-element tail depth so the port refuses it under `iar.xml-depth`
            // and not under a syntax error. The pin has no depth cap and throws
            // on the same bytes, so this is the case that shows the bound
            // Ferroan adds over Pin10 changes no observable the recording
            // carries. 65 is `MAX_TAIL_DEPTH + 1` as
            // `the_iar_route_reports_the_depth_cap_under_the_iar_id` builds it;
            // the count is written here and not imported, so a change to the
            // Rust constant moves the bound's witness and leaves this case
            // recording what the pin logs for the bytes it carries.
            new("object-after-root", 11, false, false, false, false, CreatorOspa, "",
                (objectAsset, taskAsset, user, creator) =>
                [
                    ("Holder", objectAsset, creator),
                ],
                MemberText: AfterRootMember()),
            // The IAR path's coalesced branch, measured end to end. The member
            // is two groups through the pin's own coalesced serializer, and
            // the stored row is the pin's `ToXml(coa)` re-serialization of the
            // rewritten coalescence. The two groups' parts and items start from
            // two different strangers, so a modifier that visited only the
            // first group leaves the second one's owners behind and the stored
            // row shows it; the map holds the object's own asset id and the
            // first group's item asset id, so the hoisted part guard (542)
            // rewrites both groups' part creators, the per-item guard (548)
            // rewrites the first group's item creator, and the second group's
            // item creator survives as its stranger's — the two guards and the
            // two groups cannot hide behind one value. The groups sit at
            // different positions and the second part carries a non-zero scale,
            // so the stored document's `<CoalescedObject>` size and each
            // wrapper's offset attributes are computed geometry rather than
            // the zeros a single centered group gives.
            new("object-coalesced", 8, false, false, false, false, CreatorOspa, "",
                (objectAsset, taskAsset, user, creator) =>
                [
                    ("Holder", objectAsset, creator),
                    ("Script", taskAsset, creator),
                ],
                Coalesced: true),
            // The binary branch of `Util.LogFailedXML`, the one part of the
            // failure line no recording carried. `object-failed-xml` places
            // its U+0001 past the cut, so the pin shows text there; this
            // member puts U+0001 at unit 0 and has no root for either reader
            // to finish, so the cut at 4577-4578 runs first, the
            // control-character test at 4580-4587 finds the character inside
            // the shown text, and the pin logs its replacement on both pairs:
            // `Failed XML (260 bytes) = Unprintable binary data`, with the
            // whole text's length beside it — a line that quoted the shown
            // text's 253 characters would be a mutant's, not the pin's.
            new("object-binary-data", 12, false, false, false, false, CreatorOspa, "",
                (objectAsset, taskAsset, user, creator) =>
                [
                    ("Holder", objectAsset, creator),
                ],
                MemberText: BinaryProbeMember()),
            // TryFromXml's reader throwing on a readable coalesced root's
            // body: `LoadXml` (143–144) sits inside the try at 125, so its
            // catch (173–178) logs the [COALESCED SCENE OBJECTS SERIALIZER]
            // pair beside the [SERIALIZER] one and the member records five
            // rewrite lines. The body is an attribute without its `=` — a
            // well-formedness error .NET refuses and the port's parser
            // refuses — inside a properly closed root, so the root end is
            // readable and the tail empty and the pair's presence is the
            // reader's answer and not the text's. `object-coalesced`'s
            // zero-component sibling records the warning-only abort; this
            // records the pair.
            new("object-coalesced-malformed", 13, false, false, false, false, CreatorOspa, "",
                (objectAsset, taskAsset, user, creator) =>
                [
                    ("Holder", objectAsset, creator),
                ],
                MemberText: "<CoalescedObject x=\"0\" y=\"0\" z=\"0\"><a b></a></CoalescedObject>"),
            // The namespaced root, which is TryFromXml's other silent false:
            // its reader's root-name check passes, `LoadXml` accepts the
            // document, and `SelectSingleNode("/CoalescedObject")` answers
            // null (145–147), so the pin logs no coalesced pair and records
            // three lines. The port has to tell this shape from the
            // body-refused one above, and the two recordings are what tell
            // them apart.
            new("object-coalesced-namespaced", 14, false, false, false, false, CreatorOspa, "",
                (objectAsset, taskAsset, user, creator) =>
                [
                    ("Holder", objectAsset, creator),
                ],
                MemberText: "<CoalescedObject xmlns=\"urn:ferroan:coalesced\" x=\"0\" y=\"0\" z=\"0\"></CoalescedObject>"),
        ];
    }

    /// The member `object-after-root` carries: a closed root and 65 elements
    /// after it.
    static string AfterRootMember()
    {
        var builder = new StringBuilder("<SceneObjectGroup></SceneObjectGroup>");
        for (int i = 0; i < 65; i++)
            builder.Append("<a>");
        for (int i = 0; i < 65; i++)
            builder.Append("</a>");
        return builder.ToString();
    }

    /// The member `object-failed-xml` carries: text that will not parse and is
    /// past `Util.LogFailedXML`'s cut, so the line the pin records pins both the
    /// length it quotes and the text it shows.
    ///
    /// 248 `a`, one character outside the BMP, `b`, U+0001 and 60 `c` are 312
    /// UTF-16 code units, 311 scalar values and 314 UTF-8 bytes, so a port that
    /// counted scalar values quoted 311 and one that cut at 250 of them showed
    /// one character more. The cut falls after the emoji's second unit, which
    /// puts both the `b` and the control character past it: that is the shape
    /// which tells 4577-4587's "cut, then test for a control character" apart
    /// from "test, then cut", and the control character never reaches the line.
    static string CutProbeMember()
    {
        return new string('a', 248) + "\U0001F642" + "b" + "\u0001" + new string('c', 60);
    }

    /// The member `object-binary-data` carries: U+0001 and 259 `a`s, 260
    /// UTF-16 code units with no root for either reader to finish. The control
    /// character sits at unit 0, so when `Util.LogFailedXML`'s cut at
    /// 4577-4578 has trimmed the text to 250 units and the ellipsis, the
    /// control-character test at 4580-4587 finds it inside the shown text and
    /// the pin logs `Unprintable binary data` in its place — the branch
    /// `object-failed-xml`'s past-the-cut control character never reaches.
    static string BinaryProbeMember()
    {
        return "\u0001" + new string('a', 259);
    }

    /// One archived object document, written by the pin's own serializer so the
    /// member is a document the pin's writer produces and the port's reader
    /// already round trips.
    static string ObjectXml(
        UUID partId, UUID itemId, UUID taskAsset, UUID stranger, UUID lastOwner, UUID group,
        ObjectShape shape)
    {
        var sog = ArchivedGroup(
            partId, itemId, taskAsset, stranger, lastOwner, group, shape,
            new Vector3(64, 64, 22), Vector3.Zero, "archived", "carried");
        return SceneObjectSerializer.ToOriginalXmlFormat(sog);
    }

    /// The member `object-coalesced` carries: two groups through the pin's own
    /// coalesced serializer, so the member is a document
    /// `CoalescedSceneObjectsSerializer.ToXml` produces and the stored document
    /// is the pin's re-serialization of the rewritten `coa`
    /// (`ModifySerializedObject` 422-428, the coalesced branch at 425). The
    /// second group's ids take the case's free slots, its part sits at a
    /// different position and carries a non-zero scale, so the wrapper offsets
    /// and the `<CoalescedObject>` size are computed geometry rather than the
    /// zeros a single centered group gives: with the first group a zero-extent
    /// point at (64, 64, 22) and the second a (2, 4, 6) box at (66, 64, 22),
    /// `GetSizeAndOffsets` writes size (3, 4, 6) and offsets (0, 2, 3) and
    /// (2, 2, 3), which is what the port's `to_coalesced_xml` has to recompute
    /// to the same bytes.
    static string CoalescedXml(
        int c, UUID partId, UUID itemId, UUID taskAsset,
        UUID stranger, UUID lastOwner, UUID group, ObjectShape shape)
    {
        var first = ArchivedGroup(
            partId, itemId, taskAsset, stranger, lastOwner, group, shape,
            new Vector3(64, 64, 22), Vector3.Zero, "archived", "carried");
        var second = ArchivedGroup(
            Ids.OldItem(c, 12), Ids.OldItem(c, 13), Ids.Asset(c, 12),
            Ids.Account(c, 15), Ids.Account(c, 16), Ids.Account(c, 17), shape,
            new Vector3(66, 64, 22), new Vector3(2, 4, 6), "archived-two", "carried-two");
        var coa = new CoalescedSceneObjects(UUID.Zero);
        coa.Add(first);
        coa.Add(second);
        return CoalescedSceneObjectsSerializer.ToXml(coa);
    }

    /// One archived group: a part and its task inventory item, built the way
    /// the pin's own deserializer hands them over. The group is built before
    /// the item goes in, because the part's parent group is what
    /// `SceneObjectPartInventory` reaches for: `AddInventoryItem` writes
    /// `m_part.ParentGroup.HasGroupChanged` (1107) and a standalone part has
    /// none. `RestoreInventoryItems` (1119-1142) is the collection the
    /// deserializer hands the part's inventory — the items already carry every
    /// field — and it touches `ParentGroup` only through the null-conditional
    /// `AggregateInnerPerms`, so it needs no scene. The item's own asset id is
    /// the key the per-item guard (548) tests: `object-rewrite` puts
    /// `objectAsset` in the map and this id is not in it, `object-item-key`
    /// puts this id in it and `objectAsset` is not.
    static SceneObjectGroup ArchivedGroup(
        UUID partId, UUID itemId, UUID taskAsset,
        UUID owner, UUID lastOwner, UUID group, ObjectShape shape,
        Vector3 position, Vector3 scale, string partName, string itemName)
    {
        var box = PrimitiveBaseShape.CreateBox();
        box.Scale = scale;
        var part = new SceneObjectPart(owner, box, position, Quaternion.Identity, Vector3.Zero)
        {
            UUID = partId,
            Name = partName,
            CreatorID = owner,
            CreatorData = shape.PartCreatorData
                ? "http://identity.imservice.com/abc123/;Stranger Name"
                : string.Empty,
            OwnerID = owner,
            LastOwnerID = lastOwner,
            GroupID = group,
            CreationDate = 1700000000,
        };
        var item = new TaskInventoryItem
        {
            ItemID = itemId,
            AssetID = taskAsset,
            Name = itemName,
            Description = "carried task inventory",
            InvType = 13,
            Type = (int)AssetType.LSLText,
            CreatorID = owner,
            CreatorData = shape.ItemCreatorData
                ? "http://identity.imservice.com/def456/;Other Name"
                : string.Empty,
            OwnerID = owner,
            GroupID = group,
            CreationDate = 1700000000,
        };
        var sog = new SceneObjectGroup(part);
        part.Inventory.RestoreInventoryItems([item]);
        return sog;
    }

    /// The `GroupScriptStates` wrapper `SceneObjectGroup.SaveScriptedState`
    /// (2797-2806) writes, inserted where `ToOriginalXmlFormat` would have
    /// written it: after `StartStr` and before the group's closing tag. The
    /// block's text is the oracle's, not a captured script state — the pin's
    /// writer produces it only from a live engine, and an IAR load has none —
    /// but its shape is the writer's, element for element.
    static string WithScriptStates(string xml, UUID itemId)
    {
        const string closing = "</SceneObjectGroup>";
        int at = xml.LastIndexOf(closing, StringComparison.Ordinal);
        if (at < 0)
            throw new InvalidOperationException("the serializer wrote no closing SceneObjectGroup");
        string block =
            "<GroupScriptStates>" +
            $"<SavedScriptState UUID=\"{itemId}\">" +
            "<State Engine=\"YEngine\" UUID=\"" + itemId + "\">" +
            "<Globals></Globals>" +
            "</State>" +
            "</SavedScriptState>" +
            "</GroupScriptStates>";
        return xml[..at] + block + xml[at..];
    }

    static SeedItemSpec RealisticItem(int c, int slot, UUID folder, UUID owner, string name) =>
        new()
        {
            Id = Ids.OldItem(c, 100 + slot),
            Folder = folder,
            Owner = owner,
            Name = name,
            AssetId = Ids.Asset(c, 100 + slot),
            AssetType = 1,
            InvType = 1,
            CreatorId = owner.ToString(),
            Description = $"the {name} desc",
            BasePermissions = 0x1A2B3C4D,
            CurrentPermissions = 0x5E6F7A8B,
            EveryOnePermissions = 0x0F0F0F0F,
            NextPermissions = 0xA5A50000,
            SaleType = (byte)(slot + 1),
            SalePrice = 100 + slot,
            Flags = (uint)(0xDEADBEE0 + slot),
            GroupId = Ids.Asset(c, 200 + slot),
            GroupOwned = slot == 2,
            CreationDate = 1700000000,
        };
}
/// Q683: the in-process HTTP server `GetStream`'s http/https branch fetches
/// from. Routes: `/case` serves `Payload`, `/zero` an empty 200, `/redirect`
/// a 302 to `/case`, and every other path a 404. Each request is recorded
/// as "METHOD raw-target Host-header" so the fixture carries what the
/// server saw, not only what the client reported.
sealed class HttpFixture : IDisposable
{
    readonly HttpListener listener = new();
    readonly object gate = new();
    readonly List<string> seen = new();

    public int Port { get; }
    public byte[] Payload = Array.Empty<byte>();
    public string HostPort => $"127.0.0.1:{Port}";
    public string Origin => $"http://{HostPort}";

    public HttpFixture()
    {
        Port = FreePort();
        listener.Prefixes.Add($"http://{HostPort}/");
        listener.Start();
        listener.BeginGetContext(OnContext, null);
    }

    static int FreePort()
    {
        var probe = new TcpListener(IPAddress.Loopback, 0);
        probe.Start();
        int port = ((IPEndPoint)probe.LocalEndpoint).Port;
        probe.Stop();
        return port;
    }

    void OnContext(IAsyncResult ar)
    {
        HttpListenerContext context;
        try
        {
            context = listener.EndGetContext(ar);
        }
        catch (Exception)
        {
            return; // Disposed; the pending callback ends here.
        }
        try
        {
            HttpListenerRequest request = context.Request;
            lock (gate)
                seen.Add($"{request.HttpMethod} {request.RawUrl} {request.Headers["Host"]}");
            byte[] body;
            switch (request.Url.AbsolutePath)
            {
                case "/case":
                    body = Payload;
                    break;
                case "/zero":
                    body = Array.Empty<byte>();
                    break;
                case "/redirect":
                    context.Response.StatusCode = 302;
                    context.Response.RedirectLocation = "/case";
                    context.Response.Close();
                    listener.BeginGetContext(OnContext, null);
                    return;
                default:
                    context.Response.StatusCode = 404;
                    body = Encoding.UTF8.GetBytes("not found\n");
                    break;
            }
            context.Response.ContentLength64 = body.Length;
            context.Response.OutputStream.Write(body, 0, body.Length);
            context.Response.Close();
        }
        catch (Exception)
        {
            try
            {
                context.Response.Abort();
            }
            catch (Exception)
            {
                // The client gave up; nothing to record.
            }
        }
        listener.BeginGetContext(OnContext, null);
    }

    public void ClearSeen()
    {
        lock (gate)
            seen.Clear();
    }

    public List<string> Snapshot()
    {
        lock (gate)
            return seen.ToList();
    }

    public void Dispose() => listener.Close();
}

/// The load-path shapes the recorded sources resolve. Each is text the pin's
/// `GetStream` sees; the recorded verdict is the pin's own.
static class SourceList
{
    public static List<(string Name, Func<Oracle, string> Resolve)> Cases() =>
    [
        // The File.Exists branch: an existing file loads as itself, even
        // when the text would also parse as a URI. The paths are absolute
        // so the replay resolves them without a working directory of its
        // own; the verdicts do not depend on which one.
        ("plain-existing", o => Path.Combine(o.ScratchDir, "source-existing.iar")),
        ("colon-named-file", o => Path.Combine(o.ScratchDir, "http:colon")),
        ("padded-path", o => " " + Path.Combine(o.ScratchDir, "source-existing.iar") + " "),
        // The UriFormatException branch: the raw argument in the message.
        ("plain-missing", _ => "no-such-file.iar"),
        ("rooted-missing", _ => "/no-such-rooted-file.iar"),
        ("empty-path", _ => ""),
        ("windows-path", _ => @"C:\Users\example\x.iar"),
        // The file scheme: AbsolutePath stays escaped and drops the host.
        ("file-uri-existing", o => "file://" + Path.Combine(o.ScratchDir, "source-existing.iar")),
        ("file-uri-escaped-name", o => "file://" + Path.Combine(o.ScratchDir, "a%20b.iar")),
        ("file-uri-missing", o => "file://" + Path.Combine(o.ScratchDir, "no-such-file-uri.iar")),
        ("file-uri-host", o => "file://localhost" + Path.Combine(o.ScratchDir, "source-existing.iar")),
        ("file-uri-query", o => "file://" + Path.Combine(o.ScratchDir, "source-existing.iar") + "?ignored=1"),
        ("file-uri-opaque", _ => "file:source-existing.iar"),
        // The http branch, through the recorded listener.
        ("http-plain", o => o.Origin + "/case"),
        ("http-query", o => o.Origin + "/case?x=1"),
        ("http-upper-scheme", o => "HTTP://" + o.Origin["http://".Length..] + "/case"),
        ("http-404", o => o.Origin + "/404"),
        ("http-zero", o => o.Origin + "/zero"),
        ("http-redirect", o => o.Origin + "/redirect"),
        ("http-userinfo", o => "http://user:pass@" + o.HostPort + "/case"),
        ("http-empty-host", _ => "http:///case"),
        ("http-bad-port", _ => "http://127.0.0.1:99999/case"),
        ("http-dead-port", _ => "http://127.0.0.1:1/case"),
        // The unsupported-scheme branch: the raw argument in the message.
        ("ftp-scheme", _ => "ftp://127.0.0.1/source-existing.iar"),
        ("garbage-scheme", _ => "gopher://127.0.0.1/x"),
    ];
}

/// One crafted bulk-update item event input.
sealed class ItemCase
{
    public required string Name;
    public required UUID Transaction;
    public required Func<InventoryItemBase> Build;
}

/// The crafted items the recorded events carry. Every field the handler
/// reads gets a value that separates the encoding paths: zero and set
/// UUIDs, empty, escaped, over-length and boundary-split names, masks at
/// both ends of the range, negative sbyte casts, flags inside and outside
/// the wire mask, and two creation dates.
static class ItemList
{
    static readonly UUID Owner = new("77777777-8888-4999-9aaa-000000000002");

    static UUID T(int n) => new($"11111111-2222-4333-8444-0000000000{n:x2}");

    public static List<ItemCase> Cases() =>
    [
        new()
        {
            Name = "item-plain",
            Transaction = T(1),
            Build = () => new InventoryItemBase(Ids.OldItem(800, 0), Owner)
            {
                Folder = Ids.Folder(800, 0),
                Name = "Potion",
                Description = "A red potion",
                AssetID = Ids.Asset(800, 0),
                AssetType = 1,
                InvType = 1,
                CreatorId = Owner.ToString(),
                CreationDate = 1700000000,
                BasePermissions = 0x1A2B3C4D,
                CurrentPermissions = 0x5E6F7A8B,
                EveryOnePermissions = 0x0F0F0F0F,
                NextPermissions = 0xA5A50000,
                GroupPermissions = 0x12345678,
                SaleType = 0,
                SalePrice = 0,
                Flags = 0x00200100,
                GroupID = UUID.Zero,
                GroupOwned = false,
            },
        },
        new()
        {
            Name = "item-empty-names",
            Transaction = T(2),
            Build = () => new InventoryItemBase(Ids.OldItem(800, 1), Owner)
            {
                Folder = Ids.Folder(800, 0),
                Name = "",
                Description = "",
                AssetID = Ids.Asset(800, 1),
                AssetType = 1,
                InvType = 1,
                CreatorId = Owner.ToString(),
                CreationDate = 1700000000,
            },
        },
        new()
        {
            Name = "item-escapes",
            Transaction = T(3),
            Build = () => new InventoryItemBase(Ids.OldItem(800, 2), Owner)
            {
                Folder = Ids.Folder(800, 0),
                Name = "A & B <C> \"D\" 'E'",
                Description = "amp& lt< gt> apos' quot\"",
                AssetID = Ids.Asset(800, 2),
                AssetType = 1,
                InvType = 1,
                CreatorId = Owner.ToString(),
                CreationDate = 1700000000,
            },
        },
        new()
        {
            Name = "item-long-name",
            Transaction = T(4),
            Build = () => new InventoryItemBase(Ids.OldItem(800, 3), Owner)
            {
                Folder = Ids.Folder(800, 0),
                Name = new string('L', 300),
                Description = new string('d', 300),
                AssetID = Ids.Asset(800, 3),
                AssetType = 1,
                InvType = 1,
                CreatorId = Owner.ToString(),
                CreationDate = 1700000000,
            },
        },
        new()
        {
            Name = "item-multibyte-boundary",
            Transaction = T(5),
            Build = () => new InventoryItemBase(Ids.OldItem(800, 4), Owner)
            {
                Folder = Ids.Folder(800, 0),
                // 254 ASCII bytes plus a two-byte character: the 255-byte
                // osUTF8 cut lands inside the character.
                Name = new string('a', 254) + "é",
                Description = new string('b', 255),
                AssetID = Ids.Asset(800, 4),
                AssetType = 1,
                InvType = 1,
                CreatorId = Owner.ToString(),
                CreationDate = 1700000000,
            },
        },
        new()
        {
            Name = "item-zero-uuids",
            Transaction = T(6),
            Build = () => new InventoryItemBase(UUID.Zero, UUID.Zero)
            {
                Folder = UUID.Zero,
                Name = "Zeroed",
                Description = "",
                AssetID = UUID.Zero,
                AssetType = 1,
                InvType = 1,
                CreatorId = "",
                CreationDate = 1700000000,
            },
        },
        new()
        {
            Name = "item-full-masks",
            Transaction = T(7),
            Build = () => new InventoryItemBase(Ids.OldItem(800, 5), Owner)
            {
                Folder = Ids.Folder(800, 0),
                Name = "Masked",
                Description = "",
                AssetID = Ids.Asset(800, 5),
                AssetType = 1,
                InvType = 1,
                CreatorId = Owner.ToString(),
                CreationDate = 1700000000,
                BasePermissions = uint.MaxValue,
                CurrentPermissions = uint.MaxValue,
                EveryOnePermissions = uint.MaxValue,
                NextPermissions = uint.MaxValue,
                GroupPermissions = uint.MaxValue,
                GroupID = UUID.Zero,
            },
        },
        new()
        {
            Name = "item-negative-sbyte",
            Transaction = T(8),
            Build = () => new InventoryItemBase(Ids.OldItem(800, 6), Owner)
            {
                Folder = Ids.Folder(800, 0),
                Name = "Signed",
                Description = "",
                AssetID = Ids.Asset(800, 6),
                // Both casts land negative as sbyte.
                AssetType = 201,
                InvType = 200,
                CreatorId = Owner.ToString(),
                CreationDate = 1700000000,
            },
        },
        new()
        {
            Name = "item-flags-high",
            Transaction = T(9),
            Build = () => new InventoryItemBase(Ids.OldItem(800, 7), Owner)
            {
                Folder = Ids.Folder(800, 0),
                Name = "Flagged",
                Description = "",
                AssetID = Ids.Asset(800, 7),
                AssetType = 1,
                InvType = 1,
                CreatorId = Owner.ToString(),
                CreationDate = 1700000000,
                // Only the bits inside 0x2000ff survive the wire mask.
                Flags = uint.MaxValue,
            },
        },
        new()
        {
            Name = "item-epoch-date",
            Transaction = T(10),
            Build = () => new InventoryItemBase(Ids.OldItem(800, 8), Owner)
            {
                Folder = Ids.Folder(800, 0),
                Name = "Epoch",
                Description = "",
                AssetID = Ids.Asset(800, 8),
                AssetType = 1,
                InvType = 1,
                CreatorId = Owner.ToString(),
                CreationDate = 0,
            },
        },
        new()
        {
            Name = "item-group-owned",
            Transaction = T(11),
            Build = () => new InventoryItemBase(Ids.OldItem(800, 9), Owner)
            {
                Folder = Ids.Folder(800, 0),
                Name = "Grouped",
                Description = "",
                AssetID = Ids.Asset(800, 9),
                AssetType = 1,
                InvType = 1,
                CreatorId = Owner.ToString(),
                CreationDate = 1700000000,
                GroupID = Ids.Asset(800, 10),
                GroupOwned = true,
            },
        },
        new()
        {
            Name = "item-sale",
            Transaction = T(12),
            Build = () => new InventoryItemBase(Ids.OldItem(800, 10), Owner)
            {
                Folder = Ids.Folder(800, 0),
                Name = "Sold Thing",
                Description = "",
                AssetID = Ids.Asset(800, 11),
                AssetType = 1,
                InvType = 1,
                CreatorId = Owner.ToString(),
                CreationDate = 1700000000,
                SaleType = 3,
                SalePrice = 999999,
            },
        },
        // The recorded truncation cases all lose their multibyte characters
        // to the 255-byte cut, so nothing yet settles whether the encoder
        // passes non-ASCII through as UTF-8 or escapes it to entities. This
        // case keeps every character whole and mixes them with the five
        // escaped ASCII ones.
        new()
        {
            Name = "item-unicode",
            Transaction = T(13),
            Build = () => new InventoryItemBase(Ids.OldItem(800, 11), Owner)
            {
                Folder = Ids.Folder(800, 0),
                Name = "Café — 日本語 🎸",
                Description = "ünïcödé <b> & \"q\" 's'",
                AssetID = Ids.Asset(800, 12),
                AssetType = 1,
                InvType = 1,
                CreatorId = Owner.ToString(),
                CreationDate = 1700000000,
            },
        },
    ];
}

/// A transcription of the pinned `SendBulkUpdateInventoryFolderRecursive`
/// (`Source/OpenSim.Region.ClientStack.LindenUDP/LLClientView.cs`
/// 2726–2780) and its flush tail (`SendBulkUpdateInventoryFolder`,
/// 2692–2719) at OpenSim-NGC/OpenSim-Tranquillity @
/// 7dbaf74dd6d4c520d31875b7e37a31fade29323a (BSD-3-Clause, copyright
/// OpenSimulator contributors): the folder block added before the contents,
/// items sent five per packet taken from the end of the list, the block list
/// reset after each items packet with the folder re-added when items remain,
/// subfolders recursed in list order, and whatever blocks remain flushed as
/// one final packet with empty `ItemData`. The transcription is this file's
/// own code over the real inventory service — the real `LLClientView` needs
/// a connected client circuit, which no oracle harness has — and the
/// recording adds the `order` and `inputs` the pin does not keep. Each
/// packet is serialized by the pinned OpenMetaverse `BulkUpdateInventoryPacket`,
/// so the recorded bytes are the pinned ones and not a Ferroan round trip.
static class PacketWalk
{
    const int MaxItemsPerPacket = 5;

    public static JsonArray Walk(UUID agentId, UUID transaction, InventoryFolderBase root,
        IInventoryService inv, JsonArray order, JsonArray inputs)
    {
        var packets = new JsonArray();
        List<BulkUpdateInventoryPacket.FolderDataBlock> blocks = new();
        Recursive(agentId, transaction, root, inv, ref blocks, packets, order, inputs);
        if (blocks.Count > 0)
        {
            packets.Add(PacketJson(NewPacket(agentId, transaction, blocks.ToArray(),
                Array.Empty<BulkUpdateInventoryPacket.ItemDataBlock>())));
        }
        return packets;
    }

    static void Recursive(UUID agentId, UUID transaction, InventoryFolderBase folder,
        IInventoryService inv, ref List<BulkUpdateInventoryPacket.FolderDataBlock> blocks,
        JsonArray packets, JsonArray order, JsonArray inputs)
    {
        blocks.Add(FolderBlock(folder));

        InventoryCollection contents = inv.GetFolderContent(agentId, folder.ID);
        List<InventoryItemBase> items = contents.Items;

        // The stored item every block below is built from, recorded before
        // the walk removes items from the list, so the replay feeds the
        // pin's own input and not a read-back of its output.
        foreach (InventoryItemBase item in items)
            inputs.Add(WalkItemFields(item));

        // The storage order the walk takes its items and subfolders from,
        // recorded before the walk mutates the item list.
        var itemIds = new JsonArray();
        foreach (InventoryItemBase item in items)
            itemIds.Add(item.ID.ToString());
        var subIds = new JsonArray();
        foreach (InventoryFolderBase sub in contents.Folders)
            subIds.Add(sub.ID.ToString());
        order.Add(new JsonObject
        {
            ["folder"] = folder.ID.ToString(),
            ["items"] = itemIds,
            ["subfolders"] = subIds,
        });

        while (items.Count > 0)
        {
            BulkUpdateInventoryPacket packet = NewPacket(agentId, transaction, blocks.ToArray(), null);

            int itemsToSend = items.Count > MaxItemsPerPacket ? MaxItemsPerPacket : items.Count;
            packet.ItemData = new BulkUpdateInventoryPacket.ItemDataBlock[itemsToSend];

            for (int i = 0; i < itemsToSend; i++)
            {
                // Remove from the end of the list, as the pin does.
                packet.ItemData[i] = ItemBlock(items[^1]);
                items.RemoveAt(items.Count - 1);
            }

            packets.Add(PacketJson(packet));

            blocks = new List<BulkUpdateInventoryPacket.FolderDataBlock>();

            // If another items packet follows it carries just this folder.
            if (items.Count > 0)
                blocks.Add(FolderBlock(folder));
        }

        List<InventoryFolderBase> subFolders = contents.Folders;
        for (int indx = 0; indx < subFolders.Count; ++indx)
        {
            Recursive(agentId, transaction, subFolders[indx], inv, ref blocks, packets, order, inputs);
        }
    }

    /// The stored item's fields as the block generator reads them, recorded
    /// as the walk's input: the raw pre-cut name and description, the raw
    /// pre-mask flags, the parsed creator uuid, and every mask the block
    /// carries under the name the packet gives it.
    static JsonObject WalkItemFields(InventoryItemBase item) => new()
    {
        ["item_id"] = item.ID.ToString(),
        ["asset_id"] = item.AssetID.ToString(),
        ["creator_id"] = item.CreatorIdAsUuid.ToString(),
        ["folder"] = item.Folder.ToString(),
        ["owner"] = item.Owner.ToString(),
        ["group_id"] = item.GroupID.ToString(),
        ["group_owned"] = item.GroupOwned,
        ["name"] = item.Name,
        ["description"] = item.Description,
        ["inv_type"] = item.InvType,
        ["asset_type"] = item.AssetType,
        ["sale_type"] = item.SaleType,
        ["sale_price"] = item.SalePrice,
        ["base_mask"] = item.BasePermissions,
        ["owner_mask"] = item.CurrentPermissions,
        ["everyone_mask"] = item.EveryOnePermissions,
        ["next_mask"] = item.NextPermissions,
        ["group_mask"] = item.GroupPermissions,
        ["flags"] = item.Flags,
        ["creation_date"] = item.CreationDate,
    };

    static BulkUpdateInventoryPacket NewPacket(UUID agentId, UUID transaction,
        BulkUpdateInventoryPacket.FolderDataBlock[] folders,
        BulkUpdateInventoryPacket.ItemDataBlock[] items)
    {
        BulkUpdateInventoryPacket packet = new();
        packet.Header.Zerocoded = true;
        packet.AgentData.AgentID = agentId;
        packet.AgentData.TransactionID = transaction;
        packet.FolderData = folders;
        if (items != null)
            packet.ItemData = items;
        return packet;
    }

    static BulkUpdateInventoryPacket.FolderDataBlock FolderBlock(InventoryFolderBase folder) => new()
    {
        FolderID = folder.ID,
        ParentID = folder.ParentID,
        Type = (sbyte)folder.Type,
        Name = Util.StringToBytes256(folder.Name),
    };

    static BulkUpdateInventoryPacket.ItemDataBlock ItemBlock(InventoryItemBase item)
    {
        BulkUpdateInventoryPacket.ItemDataBlock block = new()
        {
            ItemID = item.ID,
            AssetID = item.AssetID,
            CreatorID = item.CreatorIdAsUuid,
            BaseMask = item.BasePermissions,
            Description = Util.StringToBytes256(item.Description),
            EveryoneMask = item.EveryOnePermissions,
            FolderID = item.Folder,
            InvType = (sbyte)item.InvType,
            Name = Util.StringToBytes256(item.Name),
            NextOwnerMask = item.NextPermissions,
            OwnerID = item.Owner,
            OwnerMask = item.CurrentPermissions,
            Type = (sbyte)item.AssetType,
            GroupID = item.GroupID,
            GroupOwned = item.GroupOwned,
            GroupMask = item.GroupPermissions,
            Flags = item.Flags & 0x2000ff,
            SalePrice = item.SalePrice,
            SaleType = item.SaleType,
            CreationDate = item.CreationDate,
        };

        block.CRC = Helpers.InventoryCRC(
            1000, 0, block.InvType,
            block.Type, block.AssetID,
            block.GroupID, 100,
            block.OwnerID, block.CreatorID,
            block.ItemID, block.FolderID,
            (uint)OpenSim.Framework.PermissionMask.All, 1,
            (uint)OpenSim.Framework.PermissionMask.All, (uint)OpenSim.Framework.PermissionMask.All,
            (uint)OpenSim.Framework.PermissionMask.All);

        return block;
    }

    static JsonObject PacketJson(BulkUpdateInventoryPacket packet)
    {
        var folderRows = new JsonArray();
        foreach (BulkUpdateInventoryPacket.FolderDataBlock block in packet.FolderData)
        {
            folderRows.Add(new JsonObject
            {
                ["id"] = block.FolderID.ToString(),
                ["parent"] = block.ParentID.ToString(),
                ["type"] = (int)block.Type,
                ["name"] = Convert.ToBase64String(block.Name),
                ["name_len"] = block.Name?.Length ?? 0,
            });
        }
        var itemRows = new JsonArray();
        foreach (BulkUpdateInventoryPacket.ItemDataBlock block in packet.ItemData)
        {
            itemRows.Add(new JsonObject
            {
                ["item_id"] = block.ItemID.ToString(),
                ["asset_id"] = block.AssetID.ToString(),
                ["creator_id"] = block.CreatorID.ToString(),
                ["folder"] = block.FolderID.ToString(),
                ["owner"] = block.OwnerID.ToString(),
                ["group_id"] = block.GroupID.ToString(),
                ["group_owned"] = block.GroupOwned,
                ["name"] = Convert.ToBase64String(block.Name),
                ["name_len"] = block.Name?.Length ?? 0,
                ["description"] = Convert.ToBase64String(block.Description),
                ["description_len"] = block.Description?.Length ?? 0,
                ["inv_type"] = (int)block.InvType,
                ["asset_type"] = (int)block.Type,
                ["sale_type"] = (int)block.SaleType,
                ["sale_price"] = block.SalePrice,
                ["base_mask"] = block.BaseMask,
                ["owner_mask"] = block.OwnerMask,
                ["everyone_mask"] = block.EveryoneMask,
                ["next_mask"] = block.NextOwnerMask,
                ["group_mask"] = block.GroupMask,
                ["flags"] = block.Flags,
                ["creation_date"] = block.CreationDate,
                ["crc"] = block.CRC,
            });
        }
        return new JsonObject
        {
            ["agent"] = packet.AgentData.AgentID.ToString(),
            ["transaction"] = packet.AgentData.TransactionID.ToString(),
            ["folders"] = folderRows,
            ["items"] = itemRows,
            ["b64"] = Convert.ToBase64String(packet.ToBytes()),
        };
    }
}
