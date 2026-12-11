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
// the asset stores (empty: Q682's boundary and the case design).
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
// Usage: IarOracle <generate|verify> <fixture-dir> --revision <sha>

using System.Globalization;
using System.IO.Compression;
using System.Reflection;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using Microsoft.Extensions.Logging;
using NDesk.Options;
using Nini.Config;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Framework.Serialization;
using OpenSim.Region.CoreModules.Avatar.Inventory.Archiver;
using OpenSim.Region.Framework.Scenes;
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

    public IarModule Module { get; }
    EventRecord lastEvent;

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

        AccountSpec user = spec.Accounts.First(a => a.Id == spec.User);
        var json = new JsonObject
        {
            ["name"] = spec.Name,
            ["compare"] = spec.Compare,
            ["command"] = ArrayNode(spec.Command),
            ["merge"] = spec.Merge,
            ["inv_path"] = spec.InvPath,
            ["archive"] = Convert.ToBase64String(archive),
            ["user"] = new JsonObject { ["first"] = user.First, ["last"] = user.Last },
            ["pre_runs"] = new JsonArray(spec.PreRuns.Select(ArrayNode).ToArray()),
            ["seed"] = SeedNode(spec, user),
        };
        json["part_a"] = spec.PartA ? RunPartA(spec, archive) : null;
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

    JsonObject RunPartA(CaseSpec spec, byte[] archive)
    {
        File.WriteAllBytes(Path.Combine(scratch, ArchiveName), archive);

        long start = NowSeconds();
        foreach (string[] preRun in spec.PreRuns)
        {
            logs.Clear();
            lastEvent = null;
            RunHandler(preRun);
        }
        logs.Clear();
        lastEvent = null;
        string optionException = RunHandler(spec.Command);
        long end = NowSeconds();

        var part = new JsonObject { ["logs"] = logs.JsonRows() };
        part["option_exception"] = optionException == null ? null : JsonValue.Create(optionException);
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
        var tokenizer = new Tokenizer(SeedIds(spec));
        var rows = new JsonArray();
        DumpFolder(root, rows, start, end);
        foreach (JsonNode row in rows)
            FoldRow((JsonObject)row, tokenizer);
        part["tree"] = rows;
        return part;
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
            state.Stores.Add(new JsonObject
            {
                ["asset_id"] = asset.FullID.ToString(),
                ["name"] = asset.Name,
                ["type"] = asset.Type,
                ["data_length"] = asset.Data?.Length ?? -1,
            });
            return true;
        }
        throw new NotSupportedException($"the asset stub was asked for {method}");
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
        // counter's debug line fires at the multiple of fifty. Part B would
        // record the stores the pin makes, which Q682 does not, so only
        // Part A runs.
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
        // deserializes and rewrites before storing (TB164's territory, Q686);
        // Q682 stores no asset body and never parses one. Part B would record
        // the stores the pin makes, which Q682 does not, so only Part A runs:
        // the tally line pins that every listed extension is recognised, and a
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

        return cases;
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