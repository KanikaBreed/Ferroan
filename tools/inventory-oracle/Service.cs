// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// The inventory service suite: the pinned XInventoryService and
// XInventoryConnectorPostHandler on a loopback BaseHttpServer, over SQLite,
// the one backend the Q28a store speaks. Every observation is what the pin
// answers, including the Failure document, the zero-uuid tail of
// GETMULTIPLEFOLDERSCONTENT, the empty result set of a bad GETMULTIPLEITEMS
// principal and the row a NULL creatorID throws on, so a port that answers a
// different document fails here.

using System.Data.SQLite;
using System.Net;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using Microsoft.Extensions.Logging;
using Nini.Config;
using OpenMetaverse;
using OpenSim.Data;
using OpenSim.Data.SQLite;
using OpenSim.Framework;
using OpenSim.Framework.Servers.HttpServer;
using OpenSim.Framework.ServiceAuth;
using OpenSim.Server.Handlers.Inventory;

/// One POST per step, and the reply the pin gave. `table` records both tables
/// whole; `tableAgent` records the one agent's rows instead, which is what a
/// write step carries so the fixture stays the size of the effect rather than
/// the whole database after every write.
delegate string PostStep(
    string label,
    string body,
    bool shard = false,
    bool table = false,
    string tableAgent = null);

/// One statement the fixture seeds. The rows are either the state that must be
/// in place before the first POST — the read trees and the write-era trees — or
/// state the store cannot produce: a NULL cell is one the store never writes.
delegate void SqlStep(string label, string statement, bool table = false);

static class InventoryServiceCases
{
    const string AgentA = "11111111-1111-4111-8111-111111111111";
    const string AgentB = "22222222-2222-4222-8222-222222222222";
    const string AgentC = "33333333-3333-4333-8333-333333333333";
    const string AgentD = "44444444-4444-4444-8444-444444444444";
    const string Zero = "00000000-0000-0000-0000-000000000000";

    // Agent A's tree: the root, a child folder, an empty folder, a folder of
    // type 0, a folder of type -1 that only a narrowed TYPE can reach, and the
    // folder that holds the NULL-creatorID row.
    const string RootA = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    const string ObjectsA = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
    const string EmptyA = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";
    const string ZeroTypeA = "dddddddd-dddd-4ddd-8ddd-dddddddddddd";
    const string NegativeTypeA = "ffffffff-ffff-4fff-8fff-ffffffffffff";
    const string NullFolderA = "eeeeeeee-eeee-4eee-8eee-eeeeeeeeee01";

    // Agent B has two root folders and the one named "My Inventory" is the
    // second, so GetRootFolder's name preference is observable. Agent C has
    // two and neither carries the name, so the first is observable.
    const string RootB1 = "eeeeeeee-eeee-4eee-8eee-eeeeeeeeee11";
    const string RootB2 = "eeeeeeee-eeee-4eee-8eee-eeeeeeeeee12";
    const string RootC1 = "12121212-1212-4212-8212-121212121212";
    const string RootC2 = "13131313-1313-4313-8313-131313131313";

    // The items of Agent A, in ObjectsA unless said otherwise.
    const string ItemNote = "11111111-2222-4222-8222-222222222201";
    const string ItemGesture = "11111111-2222-4222-8222-222222222202";
    const string ItemIdleGesture = "11111111-2222-4222-8222-222222222203";
    const string ItemFlaggedTexture = "11111111-2222-4222-8222-222222222204";
    const string ItemBlankDescription = "11111111-2222-4222-8222-222222222205";
    const string ItemMarkedName = "11111111-2222-4222-8222-222222222206";
    const string ItemTwoPartCreator = "11111111-2222-4222-8222-222222222207";
    const string ItemEmptyCreator = "11111111-2222-4222-8222-222222222208";
    const string ItemPermLow = "11111111-2222-4222-8222-222222222210";
    const string ItemPermHigh = "11111111-2222-4222-8222-222222222211";
    const string ItemRootLevel = "11111111-2222-4222-8222-222222222209";
    const string ItemOfB = "11111111-2222-4222-8222-222222222220";
    const string ItemNullCreator = "11111111-2222-4222-8222-222222222230";

    /// The asset the two permission rows share. Their `inventoryCurrentPermissions`
    /// OR is what `GETASSETPERMISSIONS` answers for Agent A.
    const string PermAsset = "99999999-9999-4999-8999-999999999999";
    const string CreatorUuid = "2a4880b6-b7a3-690a-2049-bfbe38eafb9f";
    const string OtherCreator = "aabbccdd-eeff-4a1b-8c2d-3e4f50617283";

    // ---- Q28e's write agents ----
    // E is fresh; F is a root with three of the system folders under it; G is
    // the AllowDelete record's untouched tree; H is the trash tree the deletes
    // walk; I is the folder and item tree the adds, updates and moves write;
    // J has a root-level folder that is not named "My Inventory"; K is the
    // Lost And Found tree the TB284 cases walk.
    const string AgentE = "e1e1e1e1-e1e1-4e1e-8e1e-e1e1e1e1e1e1";
    const string AgentF = "f2f2f2f2-f2f2-4f2f-8f2f-f2f2f2f2f2f2";
    const string AgentG = "a7a7a7a7-a7a7-4a7a-8a7a-a7a7a7a7a7a7";
    const string AgentH = "b8b8b8b8-b8b8-4b8b-8b8b-b8b8b8b8b8b8";
    const string AgentI = "c9c9c9c9-c9c9-4c9c-8c9c-c9c9c9c9c9c9";
    const string AgentJ = "d0d0d0d0-d0d0-4d0d-8d0d-d0d0d0d0d0d0";
    const string AgentK = "e2e2e2e2-e2e2-4e2e-8e2e-e2e2e2e2e2e2";

    // F's seeded tree, so CreateUserInventory has sixteen system folders and
    // the Friends and All chain left to create.
    const string RootF = "f2f2f2f2-f2f2-4f2f-8f2f-f2f2f2f2f201";
    const string AnimF = "f2f2f2f2-f2f2-4f2f-8f2f-f2f2f2f2f202";
    const string TexF = "f2f2f2f2-f2f2-4f2f-8f2f-f2f2f2f2f203";
    const string ObjF = "f2f2f2f2-f2f2-4f2f-8f2f-f2f2f2f2f204";

    // G's tree, which the AllowDelete record writes and no step touches.
    const string RootG = "a7a7a7a7-a7a7-4a7a-8a7a-a7a7a7a7a701";
    const string TrashG = "a7a7a7a7-a7a7-4a7a-8a7a-a7a7a7a7a702";
    const string UnderTrashG = "a7a7a7a7-a7a7-4a7a-8a7a-a7a7a7a7a703";
    const string NormalG = "a7a7a7a7-a7a7-4a7a-8a7a-a7a7a7a7a704";
    const string ItemUnderTrashG = "a7a7a7a7-a7a7-4a7a-8a7a-a7a7a7a7a711";
    const string ItemNormalG = "a7a7a7a7-a7a7-4a7a-8a7a-a7a7a7a7a712";
    const string LinkG = "a7a7a7a7-a7a7-4a7a-8a7a-a7a7a7a7a713";
    const string LinkFolderG = "a7a7a7a7-a7a7-4a7a-8a7a-a7a7a7a7a714";

    // H's tree: trash and what is under it, a normal folder with a child
    // folder and an item each, and a three-deep chain under the root.
    const string RootH = "b8b8b8b8-b8b8-4b8b-8b8b-b8b8b8b8b801";
    const string TrashH = "b8b8b8b8-b8b8-4b8b-8b8b-b8b8b8b8b802";
    const string UnderTrashH = "b8b8b8b8-b8b8-4b8b-8b8b-b8b8b8b8b803";
    const string ItemUnderTrashH = "b8b8b8b8-b8b8-4b8b-8b8b-b8b8b8b8b811";
    const string NormalH = "b8b8b8b8-b8b8-4b8b-8b8b-b8b8b8b8b804";
    const string ItemNormalH = "b8b8b8b8-b8b8-4b8b-8b8b-b8b8b8b8b812";
    const string NormalSubH = "b8b8b8b8-b8b8-4b8b-8b8b-b8b8b8b8b805";
    const string ItemNormalSubH = "b8b8b8b8-b8b8-4b8b-8b8b-b8b8b8b8b813";
    const string DeepOneH = "b8b8b8b8-b8b8-4b8b-8b8b-b8b8b8b8b806";
    const string ItemDeepOneH = "b8b8b8b8-b8b8-4b8b-8b8b-b8b8b8b8b814";
    const string DeepTwoH = "b8b8b8b8-b8b8-4b8b-8b8b-b8b8b8b8b807";
    const string ItemDeepTwoH = "b8b8b8b8-b8b8-4b8b-8b8b-b8b8b8b8b815";
    const string DeepThreeH = "b8b8b8b8-b8b8-4b8b-8b8b-b8b8b8b8b808";
    const string ItemDeepThreeH = "b8b8b8b8-b8b8-4b8b-8b8b-b8b8b8b8b816";

    // I's tree: the root, a folder of each type the folder writes reach, a
    // plain folder and a destination, and the items the item writes reach.
    const string RootI = "c9c9c9c9-c9c9-4c9c-8c9c-c9c9c9c9c901";
    const string ObjI = "c9c9c9c9-c9c9-4c9c-8c9c-c9c9c9c9c902";
    const string OutfitI = "c9c9c9c9-c9c9-4c9c-8c9c-c9c9c9c9c903";
    const string NoneI = "c9c9c9c9-c9c9-4c9c-8c9c-c9c9c9c9c904";
    const string PlainI = "c9c9c9c9-c9c9-4c9c-8c9c-c9c9c9c9c905";
    const string DestI = "c9c9c9c9-c9c9-4c9c-8c9c-c9c9c9c9c906";
    const string ItemOneI = "c9c9c9c9-c9c9-4c9c-8c9c-c9c9c9c9c911";
    const string ItemTwoI = "c9c9c9c9-c9c9-4c9c-8c9c-c9c9c9c9c912";
    const string LinkI = "c9c9c9c9-c9c9-4c9c-8c9c-c9c9c9c9c913";
    const string LinkFolderI = "c9c9c9c9-c9c9-4c9c-8c9c-c9c9c9c9c914";
    const string ItemTwoPartCreatorI = "c9c9c9c9-c9c9-4c9c-8c9c-c9c9c9c9c915";
    const string ItemEmptyCreatorI = "c9c9c9c9-c9c9-4c9c-8c9c-c9c9c9c9c916";
    const string ItemPlainCreatorI = "c9c9c9c9-c9c9-4c9c-8c9c-c9c9c9c9c917";

    // J's root-level folder, which is not named "My Inventory" and is the root
    // CreateUserInventory finds for J, the first when none carries the name.
    const string StrayJ = "d0d0d0d0-d0d0-4d0d-8d0d-d0d0d0d0d001";

    // K's tree: Lost And Found, a folder under it with an item and a child
    // folder with an item, and an item of its own under Lost And Found.
    const string RootK = "e2e2e2e2-e2e2-4e2e-8e2e-e2e2e2e2e201";
    const string LostK = "e2e2e2e2-e2e2-4e2e-8e2e-e2e2e2e2e202";
    const string UnderLostK = "e2e2e2e2-e2e2-4e2e-8e2e-e2e2e2e2e203";
    const string ItemUnderLostK = "e2e2e2e2-e2e2-4e2e-8e2e-e2e2e2e2e211";
    const string UnderLostSubK = "e2e2e2e2-e2e2-4e2e-8e2e-e2e2e2e2e204";
    const string ItemUnderLostSubK = "e2e2e2e2-e2e2-4e2e-8e2e-e2e2e2e2e212";
    const string ItemLostK = "e2e2e2e2-e2e2-4e2e-8e2e-e2e2e2e2e213";

    // The ids the write steps create rows with, and the ids they name in
    // refusals. Every one is known to the normalisation below, so a row
    // carrying one records as itself; only a CreateUserInventory's random ids
    // become placeholders.
    const string NewFolderI = "c9c9c9c9-c9c9-4c9c-8c9c-c9c9c9c9c921";
    const string RefusedFolderI = "c9c9c9c9-c9c9-4c9c-8c9c-c9c9c9c9c922";
    const string NulIdFolderI = "c9c9c9c9-c9c9-4c9c-8c9c-c9c9c9c9c923";
    const string LongNameFolderI = "c9c9c9c9-c9c9-4c9c-8c9c-c9c9c9c9c924";
    const string UpdateNewI = "c9c9c9c9-c9c9-4c9c-8c9c-c9c9c9c9c925";
    const string UpdateSecondSystemI = "c9c9c9c9-c9c9-4c9c-8c9c-c9c9c9c9c926";
    const string DuplicateI = "c9c9c9c9-c9c9-4c9c-8c9c-c9c9c9c9c927";
    const string PastByteFolderI = "c9c9c9c9-c9c9-4c9c-8c9c-c9c9c9c9c928";
    const string NoRootFolderD = "44444444-4444-4444-8444-444444444421";
    const string MissingFolder = "cccccccc-cccc-4ccc-8ccc-cccccccccccd";
    const string MissingItem = "11111111-2222-4222-8222-222222222299";
    const string AddItemAsset = "c9c9c9c9-c9c9-4c9c-8c9c-c9c9c9c9c931";
    const string AddItemExperience = "c9c9c9c9-c9c9-4c9c-8c9c-c9c9c9c9c932";
    const string NulAssetI = "c9c9c9c9-c9c9-4c9c-8c9c-c9c9c9c9c933";
    const string ItemAddedOne = "c9c9c9c9-c9c9-4c9c-8c9c-c9c9c9c9c941";
    const string ItemAddedTwo = "c9c9c9c9-c9c9-4c9c-8c9c-c9c9c9c9c942";
    const string ItemAddedThree = "c9c9c9c9-c9c9-4c9c-8c9c-c9c9c9c9c943";
    const string ItemAddedFour = "c9c9c9c9-c9c9-4c9c-8c9c-c9c9c9c9c944";
    const string ItemAddedFive = "c9c9c9c9-c9c9-4c9c-8c9c-c9c9c9c9c945";
    const string ItemAddedSix = "c9c9c9c9-c9c9-4c9c-8c9c-c9c9c9c9c946";
    const string ItemAddedSeven = "c9c9c9c9-c9c9-4c9c-8c9c-c9c9c9c9c947";
    const string ItemAddedEight = "c9c9c9c9-c9c9-4c9c-8c9c-c9c9c9c9c948";
    const string ItemAddedNine = "c9c9c9c9-c9c9-4c9c-8c9c-c9c9c9c9c949";
    const string ItemAddedTen = "c9c9c9c9-c9c9-4c9c-8c9c-c9c9c9c9c94a";
    const string ItemAddedEleven = "c9c9c9c9-c9c9-4c9c-8c9c-c9c9c9c9c94b";
    const string ItemReplaceI = "c9c9c9c9-c9c9-4c9c-8c9c-c9c9c9c9c94c";
    const string NewFolderG = "a7a7a7a7-a7a7-4a7a-8a7a-a7a7a7a7a721";
    const string ItemAddedG = "a7a7a7a7-a7a7-4a7a-8a7a-a7a7a7a7a741";

    /// The uuids this fixture owns. A row carrying one records as itself; a row
    /// carrying any other uuid is one `CreateUserInventory` generated with
    /// `UUID.Random()`, which differs run to run, and records as a placeholder
    /// assigned by content so the file is reproducible. `Normalize` assigns
    /// them and `docs/found/Q28e.md` names the rule; the Rust replay applies
    /// the same rule to its own snapshots.
    static readonly string[] Known =
    {
        AgentA, AgentB, AgentC, AgentD, AgentE, AgentF, AgentG, AgentH, AgentI, AgentJ, AgentK,
        Zero, RootA, ObjectsA, EmptyA, ZeroTypeA, NegativeTypeA, NullFolderA, RootB1, RootB2,
        RootC1, RootC2, ItemNote, ItemGesture, ItemIdleGesture, ItemFlaggedTexture,
        ItemBlankDescription, ItemMarkedName, ItemTwoPartCreator, ItemEmptyCreator, ItemPermLow,
        ItemPermHigh, ItemRootLevel, ItemOfB, ItemNullCreator, PermAsset, CreatorUuid,
        OtherCreator, RootF, AnimF, TexF, ObjF, RootG, TrashG, UnderTrashG, NormalG,
        ItemUnderTrashG, ItemNormalG, LinkG, LinkFolderG, RootH, TrashH, UnderTrashH,
        ItemUnderTrashH, NormalH, ItemNormalH, NormalSubH, ItemNormalSubH, DeepOneH, ItemDeepOneH,
        DeepTwoH, ItemDeepTwoH, DeepThreeH, ItemDeepThreeH, RootI, ObjI, OutfitI, NoneI, PlainI,
        DestI, ItemOneI, ItemTwoI, LinkI, LinkFolderI, ItemTwoPartCreatorI, ItemEmptyCreatorI,
        ItemPlainCreatorI, StrayJ, RootK, LostK, UnderLostK, ItemUnderLostK, UnderLostSubK,
        ItemUnderLostSubK, ItemLostK, NewFolderI, RefusedFolderI, NulIdFolderI, LongNameFolderI,
        UpdateNewI, UpdateSecondSystemI, DuplicateI, PastByteFolderI, NoRootFolderD, MissingFolder, MissingItem, AddItemAsset,
        AddItemExperience, NulAssetI, ItemAddedOne, ItemAddedTwo, ItemAddedThree, ItemAddedFour,
        ItemAddedFive, ItemAddedSix, ItemAddedSeven, ItemAddedEight, ItemAddedNine, ItemAddedTen,
        ItemAddedEleven, ItemReplaceI, NewFolderG, ItemAddedG,
    };

    /// The agents this fixture owns. A SQLite run starts from a fresh copy of
    /// the committed schema, so the clears delete nothing; they are recorded so
    /// a replay clears the same ids from a database another run left behind.
    static readonly string[] Agents =
    {
        AgentA, AgentB, AgentC, AgentD, AgentE, AgentF, AgentG, AgentH, AgentI, AgentJ, AgentK,
    };

    /// Refuses to start on a fixture id that is not a uuid. OpenMetaverse's
    /// `UUID(string)` constructor does not reject a string longer than 36
    /// characters: it parses the first 36 and drops the rest, so a
    /// 38-character constant silently becomes the 36-character id it was
    /// built by prefixing, and every write for that agent replaces one row
    /// instead of adding one. The suite made exactly that mistake for the
    /// agents F–K once; this check is why it cannot come back quietly.
    /// `Known` names every constant the suite seeds or writes, so checking
    /// it checks them all.
    static void AssertKnownShape()
    {
        var seen = new HashSet<string>(StringComparer.Ordinal);
        foreach (string value in Known)
        {
            if (value.Length != 36 || value[8] != '-' || value[13] != '-' || value[18] != '-' || value[23] != '-')
                throw new InvalidOperationException(
                    "inventory oracle: fixture uuid " + value + " is not 8-4-4-4-12; a longer id would truncate through UUID(string)");
            for (int i = 0; i < value.Length; i++)
            {
                if (i == 8 || i == 13 || i == 18 || i == 23)
                    continue;
                char c = value[i];
                if (!((c >= '0' && c <= '9') || (c >= 'a' && c <= 'f')))
                    throw new InvalidOperationException(
                        "inventory oracle: fixture uuid " + value + " is not 8-4-4-4-12 lowercase hex");
            }
            if (!seen.Add(value))
                throw new InvalidOperationException("inventory oracle: fixture uuid " + value + " is listed twice");
        }
    }

    public static int Run(string action, string pin, uint port, string path)
    {
        AssertKnownShape();
        var temporary = new List<string>();
        string ado = Prepare(temporary);
        // The temporary database is deleted on every exit path, not only the
        // success path: the service constructor, the steps, the final snapshot
        // and the verify comparison can all throw, and `Program` catches and
        // returns 1, so a failing run would otherwise leave its copy behind.
        try
        {
            if (action == "probe")
                return ProbeSuite(ado);
            return RunSuite(action, pin, port, path, ado);
        }
        finally
        {
            foreach (string file in temporary)
                TryDelete(file);
        }
    }

    /// Writes the pin's own `LogWarning` and above to stderr, so the exception
    /// text of a step the connector caught is in the run log beside the steps
    /// it belongs to. The connector's `m_log` is a `DeferredLogger` the factory
    /// resolves at the first write (`LoggerProvider.cs` 25–29), so installing
    /// the factory before the first request reaches it is enough; the factory
    /// is process-wide, and nothing else in the run reads one.
    public static void InstallConsoleLogging() =>
        LoggerProvider.LoggerFactory = new ConsoleLoggerFactory();

    sealed class ConsoleLoggerFactory : ILoggerFactory
    {
        public ILogger CreateLogger(string categoryName) => new ConsoleLogger(categoryName);

        public void AddProvider(ILoggerProvider provider)
        {
        }

        public void Dispose()
        {
        }
    }

    sealed class ConsoleLogger : ILogger
    {
        private readonly string category;

        public ConsoleLogger(string category) => this.category = category;

        public IDisposable BeginScope<TState>(TState state)
            where TState : notnull => new NoScope();

        public bool IsEnabled(LogLevel logLevel) => logLevel >= LogLevel.Warning;

        public void Log<TState>(
            LogLevel logLevel,
            EventId eventId,
            TState state,
            Exception exception,
            Func<TState, Exception, string> formatter)
        {
            if (!IsEnabled(logLevel))
                return;
            Console.Error.WriteLine($"LOG {logLevel} [{category}] {formatter(state, exception)}");
            if (exception != null)
                Console.Error.WriteLine(exception.ToString());
            Console.Error.Flush();
        }

        sealed class NoScope : IDisposable
        {
            public void Dispose()
            {
            }
        }
    }

    /// The write probe behind `service probe`, which records nothing.
    ///
    /// The suite's read steps each leak one reader on the store's static
    /// connection (`SQLiteGenericTableHandler.DoQuery` never closes it), and
    /// the suite's first write steps answered the Failure document. This runs
    /// the same reads and then the same writes at a growing number of reads,
    /// on the store and on the service, printing what each answers or throws —
    /// and once more after the leaked readers have been finalized, to tell a
    /// lock the finalizers hold apart from a write that fails on its own.
    static int ProbeSuite(string ado)
    {
        foreach (JsonObject row in Read(ado, "pragma journal_mode"))
            Console.WriteLine("PROBE journal_mode " + row.ToJsonString());

        string agent = AgentA;
        UUID agentId = UUID.Parse(agent);
        string seedFolder = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaa101";
        string seedItem = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaa102";

        var data = new SQLiteXInventoryData(ado, "XInventoryStore");
        Try("store seed folder", () => data.StoreFolder(new XInventoryFolder
        {
            folderName = "Probe Seed",
            type = 8,
            version = 0,
            folderID = UUID.Parse(seedFolder),
            agentID = agentId,
            parentFolderID = UUID.Zero
        }));
        Try("store seed item", () => data.StoreItem(new XInventoryItem
        {
            assetID = UUID.Zero,
            assetType = 1,
            inventoryName = "Probe Item",
            inventoryDescription = "probe",
            inventoryNextPermissions = 0,
            inventoryCurrentPermissions = 0,
            invType = 0,
            creatorID = "",
            inventoryBasePermissions = 0,
            inventoryEveryOnePermissions = 0,
            salePrice = 0,
            saleType = 0,
            creationDate = 0,
            groupID = UUID.Zero,
            groupOwned = 0,
            flags = 0,
            inventoryID = UUID.Parse(seedItem),
            avatarID = agentId,
            parentFolderID = UUID.Parse(seedFolder),
            inventoryGroupPermissions = 0,
            experienceID = UUID.Zero
        }));

        int[] checkpoints = [1, 2, 4, 8, 16, 32, 64, 96, 128, 192, 256];
        int next = 0;
        int write = 0;
        for (int n = 1; n <= 256; n++)
        {
            data.GetFolders(new string[] { "agentID" }, new string[] { agent });
            if (next >= checkpoints.Length || n != checkpoints[next])
                continue;
            next++;
            write++;
            string tag = write.ToString("x2");
            string made = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaa" + tag;
            string deleted = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaac" + tag;
            string added = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaad" + tag;
            Try($"store n={n} store-folder", () => data.StoreFolder(NewProbeStoreFolder(agentId, UUID.Parse(seedFolder), made)));
            Try($"store n={n} move-folder", () => data.MoveFolder(made, seedFolder));
            Try($"store n={n} delete-folders", () => data.DeleteFolders("folderID", made));
            Try($"store n={n} store-folder(second)", () => data.StoreFolder(NewProbeStoreFolder(agentId, UUID.Parse(seedFolder), deleted)));
            Try($"store n={n} delete-folders(second)", () => data.DeleteFolders("folderID", deleted));
            Try($"store n={n} store-item", () => data.StoreItem(NewProbeItem(agentId, UUID.Parse(seedFolder), added)));
            if (n == 64 || n == 256)
            {
                Collect();
                write++;
                tag = write.ToString("x2");
                made = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbb" + tag;
                Try($"store n={n} after-GC store-folder", () => data.StoreFolder(NewProbeStoreFolder(agentId, UUID.Parse(seedFolder), made)));
            }
        }

        Collect();

        var config = new IniConfigSource();
        IConfig section = config.AddConfig("InventoryService");
        section.Set(
            "LocalServiceModule",
            typeof(OpenSim.Services.InventoryService.XInventoryService).Assembly.Location
                + ":XInventoryService");
        section.Set("StorageProvider", typeof(SQLiteXInventoryData).Assembly.Location);
        section.Set("ConnectionString", ado);
        var service = new OpenSim.Services.InventoryService.XInventoryService(config);

        next = 0;
        for (int n = 1; n <= 256; n++)
        {
            service.GetRootFolder(agentId);
            if (next >= checkpoints.Length || n != checkpoints[next])
                continue;
            next++;
            write++;
            string tag = write.ToString("x2");
            string made = "cccccccc-cccc-4ccc-8ccc-cccccccccc" + tag;
            string fresh = "dddddddd-dddd-4ddd-8ddd-dddddddddd" + tag;
            Try($"service n={n} add-folder", () => service.AddFolder(NewProbeFolder(agentId, UUID.Parse(seedFolder), made)));
            Try($"service n={n} create-user-inventory", () => service.CreateUserInventory(UUID.Parse(fresh)));
            if (n == 64 || n == 256)
            {
                Collect();
                write++;
                tag = write.ToString("x2");
                made = "eeeeeeee-eeee-4eee-8eee-eeeeeeeeee" + tag;
                Try($"service n={n} after-GC add-folder", () => service.AddFolder(NewProbeFolder(agentId, UUID.Parse(seedFolder), made)));
            }
        }

        Collect();

        // The NULL-creatorID row, the one cell the store never writes: the
        // pin's DoQuery maps creatorID to String and throws mid-row on
        // DBNull, and its reader is then stuck on the item connection until a
        // finalizer releases it. What that does to the next write on the
        // folder connection — and what the finalizer pass releases — is the
        // whole of the suite's Failure-document window.
        string nullItem = "99999999-9999-4999-8999-999999999901";
        Try("null-creator seed", () =>
        {
            using var lite = new SQLiteConnection(ado);
            lite.Open();
            using var cmd = new SQLiteCommand(
                "insert into inventoryitems (assetID, assetType, inventoryName, inventoryDescription,"
                + " inventoryNextPermissions, inventoryCurrentPermissions, invType, creatorID,"
                + " inventoryBasePermissions, inventoryEveryOnePermissions, salePrice, saleType,"
                + " creationDate, groupID, groupOwned, flags, inventoryID, parentFolderID, avatarID,"
                + " inventoryGroupPermissions, experienceID) values"
                + " ('00000000-0000-0000-0000-000000000000', 1, 'Null Creator', '', 0, 0, 0, NULL,"
                + " 0, 0, 0, 0, 0, '00000000-0000-0000-0000-000000000000', 0, 0, '" + nullItem
                + "', '" + seedFolder + "', '" + agent + "', 0,"
                + " '00000000-0000-0000-0000-000000000000')", lite);
            cmd.ExecuteNonQuery();
            return true;
        });
        Try("null-creator read", () => data.GetItems(new string[] { "inventoryID" }, new string[] { nullItem }).Length);
        write++;
        string ntag = write.ToString("x2");
        Try("null-creator write before GC", () => data.StoreFolder(NewProbeStoreFolder(agentId, UUID.Parse(seedFolder), "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaae" + ntag)));
        Collect();
        Try("null-creator write after GC", () => data.StoreFolder(NewProbeStoreFolder(agentId, UUID.Parse(seedFolder), "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaf" + ntag)));

        // The HTTP phase: the suite's own bodies posted to the suite's own
        // handler over the suite's own service, with the raw rows dumped after
        // each. This is the regression check for the fixture-id truncation:
        // when the suite's constants were 38 characters (the owner's uuid plus
        // a two-digit suffix), `UUID(string)` dropped the suffix and every
        // write for an agent landed on the owner's own row. The dumps below
        // must show each write on the row the body asked for.
        var server2 = new BaseHttpServer(20282) { ListenIPAddress = IPAddress.Loopback };
        server2.AddStreamHandler(
            new XInventoryConnectorPostHandler(
                service,
                ServiceAuth.Create(config, "InventoryService"),
                new OpenSim.Server.Handlers.Base.ControlPlaneAccess(config)));
        server2.Start(false, false);
        try
        {
            using var client2 = new HttpClient(new SocketsHttpHandler { UseProxy = false })
            {
                Timeout = TimeSpan.FromSeconds(30)
            };
            void HttpPost(string label, string body)
            {
                using var request =
                    new HttpRequestMessage(HttpMethod.Post, "http://127.0.0.1:20282/xinventory");
                request.Content = new StringContent(body, Encoding.UTF8, "application/x-www-form-urlencoded");
                using var response = client2.Send(request);
                byte[] reply = response.Content.ReadAsByteArrayAsync().GetAwaiter().GetResult();
                Console.WriteLine($"PROBE http {label} => {(int)response.StatusCode} {Encoding.UTF8.GetString(reply).Replace("\n", "\\n")}");
                Console.Out.Flush();
            }
            void Dump(string what, string sql)
            {
                foreach (JsonObject row in Read(ado, sql))
                    Console.WriteLine($"PROBE {what} {row.ToJsonString()}");
                Console.Out.Flush();
            }

            string iAgent = AgentI;
            string iRoot = RootI;
            string iObj = ObjI;
            string folderSql = "select folderID, folderName, type, version, parentFolderID from inventoryfolders where agentID = '" + iAgent + "' order by folderID";
            string itemSql = "select inventoryID, inventoryName, parentFolderID, avatarID from inventoryitems where avatarID = '" + iAgent + "' order by inventoryID";
            Try("http seed", () =>
            {
                Execute(ado, "insert into inventoryfolders (folderName, type, version, folderID, agentID, parentFolderID) values ('My Inventory', 8, 1, '" + iRoot + "', '" + iAgent + "', '00000000-0000-0000-0000-000000000000')");
                Execute(ado, "insert into inventoryfolders (folderName, type, version, folderID, agentID, parentFolderID) values ('Objects', 6, 1, '" + iObj + "', '" + iAgent + "', '" + iRoot + "')");
                return true;
            });
            Dump("http rows before", folderSql);
            HttpPost("add folder to I's root", "METHOD=ADDFOLDER&ParentID=" + iRoot + "&Type=-1&Version=0&Name=New%20Folder&Owner=" + iAgent + "&ID=" + NewFolderI);
            Dump("http rows after addfolder", folderSql);
            HttpPost("add item to objects", "METHOD=ADDITEM&Description=&AssetID=2a4880b6-b7a3-690a-2049-bfbe38eafb9f&AssetType=1&Name=Added%20One&Owner=" + iAgent + "&ID=" + ItemAddedOne + "&InvType=0&Folder=" + iObj + "&CreatorId=&CreatorData=&NextPermissions=0&CurrentPermissions=0&BasePermissions=0&EveryOnePermissions=0&GroupPermissions=0&GroupID=00000000-0000-0000-0000-000000000000&GroupOwned=false&SalePrice=0&SaleType=0&Flags=0&CreationDate=1700000000");
            Dump("http items after additem", itemSql);
            HttpPost("move folder", "METHOD=MOVEFOLDER&PRINCIPAL=" + iAgent + "&ID=" + NewFolderI + "&ParentID=" + iObj);
            Dump("http rows after movefolder", folderSql);
        }
        finally
        {
            server2.Stop();
        }

        write++;
        string last = write.ToString("x2");
        Try("final store-folder", () => data.StoreFolder(NewProbeStoreFolder(agentId, UUID.Parse(seedFolder), "ffffffff-ffff-4fff-8fff-ffffffffff" + last)));
        Console.WriteLine("PROBE done");
        return 0;
    }

    static InventoryFolderBase NewProbeFolder(UUID owner, UUID parent, string id)
    {
        var folder = new InventoryFolderBase();
        folder.ParentID = parent;
        folder.Type = -1;
        folder.Version = 0;
        folder.Name = "Probe Folder " + id;
        folder.Owner = owner;
        folder.ID = UUID.Parse(id);
        return folder;
    }

    /// The store's own row type: `SQLiteXInventoryData.StoreFolder` takes an
    /// `XInventoryFolder`, and the service's `AddFolder` an
    /// `InventoryFolderBase`, so the probe builds each where it needs it.
    static XInventoryFolder NewProbeStoreFolder(UUID owner, UUID parent, string id) => new()
    {
        folderName = "Probe Folder " + id,
        type = -1,
        version = 0,
        folderID = UUID.Parse(id),
        agentID = owner,
        parentFolderID = parent
    };

    static XInventoryItem NewProbeItem(UUID avatar, UUID parent, string id) => new()
    {
        assetID = UUID.Zero,
        assetType = 1,
        inventoryName = "Probe Item " + id,
        inventoryDescription = "probe",
        inventoryNextPermissions = 0,
        inventoryCurrentPermissions = 0,
        invType = 0,
        creatorID = "",
        inventoryBasePermissions = 0,
        inventoryEveryOnePermissions = 0,
        salePrice = 0,
        saleType = 0,
        creationDate = 0,
        groupID = UUID.Zero,
        groupOwned = 0,
        flags = 0,
        inventoryID = UUID.Parse(id),
        avatarID = avatar,
        parentFolderID = parent,
        inventoryGroupPermissions = 0,
        experienceID = UUID.Zero
    };

    /// One write or read the probe runs, answered or thrown, with the stack.
    static void Try(string what, Func<object> action)
    {
        try
        {
            Console.WriteLine($"PROBE {what} => {action()}");
        }
        catch (Exception error)
        {
            Console.WriteLine($"PROBE {what} THREW {error.GetType().FullName}: {error.Message}");
            Console.WriteLine(error.StackTrace);
            if (error.InnerException != null)
                Console.WriteLine("PROBE   inner: " + error.InnerException.GetType().FullName + ": " + error.InnerException.Message);
        }
        Console.Out.Flush();
    }

    /// The finalizer pass that releases what the leaked readers hold.
    static void Collect()
    {
        GC.Collect();
        GC.WaitForPendingFinalizers();
        GC.Collect();
        Console.Out.Flush();
    }

    /// The suite itself, over the temporary connection string `Run` prepared.
    static int RunSuite(string action, string pin, uint port, string path, string ado)
    {
        InstallConsoleLogging();
        var config = new IniConfigSource();
        IConfig section = config.AddConfig("InventoryService");
        section.Set(
            "LocalServiceModule",
            typeof(OpenSim.Services.InventoryService.XInventoryService).Assembly.Location
                + ":XInventoryService");
        section.Set("StorageProvider", typeof(SQLiteXInventoryData).Assembly.Location);
        section.Set("ConnectionString", ado);

        // The pin's own service over the pin's own SQLite store, and the pin's
        // own connector handler on a loopback server, as the real Robust runs
        // them. The connector's control-plane check is commented out at the
        // pin, so the access object is constructed and never consulted.
        var service = new OpenSim.Services.InventoryService.XInventoryService(config);
        var server = new BaseHttpServer(port) { ListenIPAddress = IPAddress.Loopback };
        server.AddStreamHandler(
            new XInventoryConnectorPostHandler(
                service,
                ServiceAuth.Create(config, "InventoryService"),
                new OpenSim.Server.Handlers.Base.ControlPlaneAccess(config)));

        var steps = new List<JsonObject>();
        using var client = new HttpClient(new SocketsHttpHandler { UseProxy = false })
        {
            Timeout = TimeSpan.FromSeconds(30)
        };

        string Post(
            string label,
            string body,
            bool shard = false,
            bool table = false,
            string tableAgent = null)
        {
            Console.Error.WriteLine("STEP " + label);
            Console.Error.Flush();
            using var request =
                new HttpRequestMessage(HttpMethod.Post, "http://127.0.0.1:" + port + "/xinventory");
            request.Content = new StringContent(body, Encoding.UTF8, "application/x-www-form-urlencoded");
            if (shard)
                request.Headers.TryAddWithoutValidation("X-SecondLife-Shard", "fixture");
            using var response = client.Send(request);
            byte[] reply = response.Content.ReadAsByteArrayAsync().GetAwaiter().GetResult();
            var step = new JsonObject
            {
                ["label"] = label,
                ["kind"] = "post",
                ["route"] = "/xinventory",
                ["body"] = body,
                ["shard"] = shard,
                ["status"] = (int)response.StatusCode,
                ["contentType"] = response.Content.Headers.ContentType?.ToString() ?? "",
                ["reply"] = Convert.ToHexStringLower(reply),
            };
            if (table)
                step["table"] = Normalize(Snapshot(ado));
            if (tableAgent != null)
            {
                step["tableAgent"] = tableAgent;
                step["table"] = Normalize(Snapshot(ado, tableAgent));
            }
            steps.Add(step);
            return Encoding.UTF8.GetString(reply);
        }

        void Sql(string label, string statement, bool table = false)
        {
            Console.Error.WriteLine("STEP " + label);
            Console.Error.Flush();
            Execute(ado, statement);
            var step = new JsonObject { ["label"] = label, ["kind"] = "sql", ["sql"] = statement };
            if (table)
                step["table"] = Normalize(Snapshot(ado));
            steps.Add(step);
        }

        /// The answer with `AllowllHTTPRequestIn` true, recorded apart from the
        /// steps because the steps all run under the default configuration.
        /// `ServiceAuth.Create` reads the flag from `[Network]` then the service
        /// section (`ServiceAuth.cs` 44, `Util.cs` 2154-2174, the later section
        /// overwriting), and with the flag true and the default `AuthType` of
        /// None it adds no authenticator, so `Create` returns null and
        /// `BaseStreamHandler.Handle` runs no authentication at all
        /// (`BaseStreamHandler.cs` 54-70). The handler is the one the pin's own
        /// `Initialise` builds from that config, replaced on the running server
        /// through its own `RemoveStreamHandler`, as a second server would need
        /// a second port.
        ///
        /// The request answers without reading the store: a principal that is
        /// not UUID text takes the empty result set at
        /// `XInventoryInConnector.cs` 622-627, before `ITEMS` is read, so a
        /// replay reproduces those bytes from any state. The headerless step of
        /// the same body above records the document the pin answers without the
        /// header, and "shard refused" records the 403 this flag removes.
        JsonObject AllowedShard()
        {
            const string body = "METHOD=GETMULTIPLEITEMS&PRINCIPAL=not-a-uuid&ITEMS=" + ItemNote;
            config.AddConfig("Network").Set("AllowllHTTPRequestIn", "true");
            server.RemoveStreamHandler("POST", "/xinventory");
            server.AddStreamHandler(
                new XInventoryConnectorPostHandler(
                    service,
                    ServiceAuth.Create(config, "InventoryService"),
                    new OpenSim.Server.Handlers.Base.ControlPlaneAccess(config)));
            using var request =
                new HttpRequestMessage(HttpMethod.Post, "http://127.0.0.1:" + port + "/xinventory");
            request.Content = new StringContent(
                body, Encoding.UTF8, "application/x-www-form-urlencoded");
            request.Headers.TryAddWithoutValidation("X-SecondLife-Shard", "fixture");
            using var response = client.Send(request);
            byte[] reply = response.Content.ReadAsByteArrayAsync().GetAwaiter().GetResult();
            return new JsonObject
            {
                ["body"] = body,
                ["shard"] = true,
                ["status"] = (int)response.StatusCode,
                ["contentType"] = response.Content.Headers.ContentType?.ToString() ?? "",
                ["reply"] = Convert.ToHexStringLower(reply),
            };
        }

        /// The answers with `AuthType = TrustedGridAuthentication`, recorded
        /// apart from the steps because every step runs under the default
        /// `AuthType` of None, and apart from `shard_allowed` because that
        /// record varies the other key.
        ///
        /// `ServiceAuth.Create` adds `TrustedGridAuthentication` for that value
        /// (`ServiceAuth.cs` 49-63), and on this transport nothing can make it
        /// refuse a request: its `Authenticate` refuses only a `GridTrustContext`
        /// whose tier is Blocked and answers OK otherwise
        /// (`TrustedGridAuthentication.cs` 89-102), the only publisher of a
        /// context is `GridTrustContext.Enter` reached through
        /// `TrustedHypergridHooks.Classify` (`GridTrustContext.cs` 97-100,
        /// `TrustedHypergridHooks.cs` 120-122), and `Classify` is called only
        /// from the two gatekeeper XML-RPC handlers (`HypergridHandlers.cs` 117,
        /// 151) and from nowhere else, so `GridTrustContext.Current` is null on
        /// `POST /xinventory` and the authenticator returns true. The pin
        /// therefore serves every request under the value, which is what
        /// `inventory/open.rs` means when it accepts rather than refuses, and
        /// the compound still holds `DisallowLlHttpRequest` while
        /// `AllowllHTTPRequestIn` is false, so the shard header is refused as
        /// ever (`DisallowLlHttpRequest.cs` 46-58).
        ///
        /// The auth is built from a config source carrying the two sections
        /// `ServiceAuth.Create` reads and no other, one section per case,
        /// because that is all it reads (`ServiceAuth.cs` 43-49); the service,
        /// the connection string and the handler are the steps' own, the handler
        /// replaced on the running server as `AllowedShard` replaces it.
        ///
        /// Every case reads and the record writes nothing. The seeded one is
        /// Agent A's root, the row the seed step "seed folder My Inventory"
        /// wrote, which no step's answer depends on and which is still there:
        /// the reads leave both tables as they found them, which the final
        /// snapshot says. A write of its own is not possible here however
        /// tidy: the pin's SQLite handler opens one static connection and never
        /// disposes a reader (`SQLiteGenericTableHandler.cs` 175, its
        /// `CloseCommand` commented out at 230), so once a step has read, a
        /// second connection writing to the file is refused with "database is
        /// locked". The replay seeds the same row itself and compares.
        JsonObject TrustedGridAuth()
        {
            const string authType = "TrustedGridAuthentication";
            string rootBody = "METHOD=GETROOTFOLDER&PRINCIPAL=" + AgentA;
            var cases = new List<JsonObject>();
            foreach (string section in new[] { "InventoryService", "Network" })
            {
                var authConfig = new IniConfigSource();
                IConfig network = authConfig.AddConfig("Network");
                IConfig serviceSection = authConfig.AddConfig("InventoryService");
                (section == "Network" ? network : serviceSection).Set("AuthType", authType);
                server.RemoveStreamHandler("POST", "/xinventory");
                server.AddStreamHandler(
                    new XInventoryConnectorPostHandler(
                        service,
                        ServiceAuth.Create(authConfig, "InventoryService"),
                        new OpenSim.Server.Handlers.Base.ControlPlaneAccess(config)));
                cases.Add(Recorded(section, "the seeded root, headerless", rootBody, false));
                cases.Add(Recorded(section, "the seeded root, with the shard header", rootBody, true));
                cases.Add(Recorded(
                    section,
                    "a principal that is not UUID text",
                    "METHOD=GETROOTFOLDER&PRINCIPAL=not-a-uuid",
                    false));
            }
            return new JsonObject
            {
                ["authType"] = authType,
                ["principal"] = AgentA,
                ["root"] = RootA,
                ["cases"] = new JsonArray(cases.ToArray()),
            };
        }

        /// One recorded answer, the same fields a step's post carries and the
        /// section the value was set under beside them. It is not a step: the
        /// step list stays the suite's, and the record's cases run after it.
        JsonObject Recorded(string section, string label, string body, bool shard)
        {
            Console.Error.WriteLine("STEP " + section + ": " + label);
            Console.Error.Flush();
            using var request =
                new HttpRequestMessage(HttpMethod.Post, "http://127.0.0.1:" + port + "/xinventory");
            request.Content = new StringContent(
                body, Encoding.UTF8, "application/x-www-form-urlencoded");
            if (shard)
                request.Headers.TryAddWithoutValidation("X-SecondLife-Shard", "fixture");
            using var response = client.Send(request);
            byte[] reply = response.Content.ReadAsByteArrayAsync().GetAwaiter().GetResult();
            return new JsonObject
            {
                ["section"] = section,
                ["label"] = label,
                ["body"] = body,
                ["shard"] = shard,
                ["status"] = (int)response.StatusCode,
                ["contentType"] = response.Content.Headers.ContentType?.ToString() ?? "",
                ["reply"] = Convert.ToHexStringLower(reply),
            };
        }

        /// The answers with `AllowDelete = false`, recorded apart from the steps
        /// because every step runs under the default of true. The pin reads the
        /// value from the `[InventoryService]` section with Nini's `GetBoolean`
        /// (`XInventoryService.cs` 45, read at 77), strict: case-insensitive
        /// `true` and `false` and nothing else, a missing key the default of
        /// true, and any other value — `"1"`, `"yes"`, the empty string, a space
        /// about `true` — an `ArgumentException` that stops the service from
        /// constructing, so `inventory/open.rs` refuses the open for the same
        /// configurations (`config_allow_delete`).
        ///
        /// A second service instance over the same database reuses the pin's one
        /// static SQLite connection (`SQLiteGenericTableHandler`'s `m_initialized`
        /// is already set), so the record runs on the running server with the
        /// handler replaced, as `AllowedShard` and `TrustedGridAuth` replace it.
        /// The record's cases write Agent G's tree, which no step touches, and
        /// each carries the agent's rows. The replay runs the fixture's own seed
        /// steps — which leave G's tree as seeded, the steps writing no other
        /// agent's rows into G — and then the cases in order, comparing each
        /// reply and each filtered table.
        JsonObject NoDelete()
        {
            var config2 = new IniConfigSource();
            IConfig section2 = config2.AddConfig("InventoryService");
            section2.Set(
                "LocalServiceModule",
                typeof(OpenSim.Services.InventoryService.XInventoryService).Assembly.Location
                    + ":XInventoryService");
            section2.Set("StorageProvider", typeof(SQLiteXInventoryData).Assembly.Location);
            section2.Set("ConnectionString", ado);
            section2.Set("AllowDelete", "false");
            var service2 = new OpenSim.Services.InventoryService.XInventoryService(config2);
            server.RemoveStreamHandler("POST", "/xinventory");
            server.AddStreamHandler(
                new XInventoryConnectorPostHandler(
                    service2,
                    ServiceAuth.Create(config2, "InventoryService"),
                    new OpenSim.Server.Handlers.Base.ControlPlaneAccess(config2)));

            var cases = new List<JsonObject>();
            string Record(string label, string body)
            {
                Console.Error.WriteLine("STEP no_delete: " + label);
                Console.Error.Flush();
                using var request =
                    new HttpRequestMessage(HttpMethod.Post, "http://127.0.0.1:" + port + "/xinventory");
                request.Content = new StringContent(
                    body, Encoding.UTF8, "application/x-www-form-urlencoded");
                using var response = client.Send(request);
                byte[] reply = response.Content.ReadAsByteArrayAsync().GetAwaiter().GetResult();
                cases.Add(
                    new JsonObject
                    {
                        ["label"] = label,
                        ["body"] = body,
                        ["status"] = (int)response.StatusCode,
                        ["contentType"] = response.Content.Headers.ContentType?.ToString() ?? "",
                        ["reply"] = Convert.ToHexStringLower(reply),
                        ["tableAgent"] = AgentG,
                        ["table"] = Normalize(Snapshot(ado, AgentG)),
                    });
                return Encoding.UTF8.GetString(reply);
            }

            // The purge and delete paths refuse at once when deletes are off.
            Record(
                "purge a folder under trash with deletes off",
                "METHOD=PURGEFOLDER&PRINCIPAL=" + AgentG + "&ID=" + UnderTrashG);
            Record(
                "delete folders under trash with deletes off",
                "METHOD=DELETEFOLDERS&PRINCIPAL=" + AgentG + "&FOLDERS%5B%5D=" + UnderTrashG);
            // UpdateItem refuses the two link types at once, and a normal item
            // proceeds: the invariant check runs and the row is stored.
            Record(
                "update a link item with deletes off",
                ItemBody("UPDATEITEM", LinkG, NormalG, "Link Renamed", AgentG, assetType: "24"));
            Record(
                "update a normal item with deletes off",
                ItemBody("UPDATEITEM", ItemNormalG, NormalG, "Normal Renamed", AgentG));
            // DeleteItems with deletes off removes the link types alone: the
            // Link delete first, the LinkFolder delete only when it matched
            // nothing, and a normal item not at all.
            Record(
                "delete a normal item with deletes off",
                "METHOD=DELETEITEMS&PRINCIPAL=" + AgentG + "&ITEMS%5B%5D=" + ItemNormalG);
            Record(
                "delete a link item with deletes off",
                "METHOD=DELETEITEMS&PRINCIPAL=" + AgentG + "&ITEMS%5B%5D=" + LinkG);
            Record(
                "delete a link folder item with deletes off",
                "METHOD=DELETEITEMS&PRINCIPAL=" + AgentG + "&ITEMS%5B%5D=" + LinkFolderG);
            // The moves and the adds carry no deletes-off gate, so they proceed.
            Record(
                "move a folder with deletes off",
                "METHOD=MOVEFOLDER&PRINCIPAL=" + AgentG + "&ID=" + UnderTrashG + "&ParentID=" + NormalG);
            Record(
                "move items with deletes off",
                "METHOD=MOVEITEMS&PRINCIPAL=" + AgentG
                    + "&IDLIST%5B%5D=" + ItemUnderTrashG + "&DESTLIST%5B%5D=" + NormalG);
            Record(
                "add a folder with deletes off",
                FolderBody("ADDFOLDER", NewFolderG, "New Folder", AgentG, RootG));
            Record(
                "add an item with deletes off",
                ItemBody("ADDITEM", ItemAddedG, NormalG, "Added", AgentG));
            // CreateUserInventory carries no gate either; G has a root, so the
            // answer is false and the tree is unchanged.
            Record(
                "create user inventory with deletes off",
                "METHOD=CREATEUSERINVENTORY&PRINCIPAL=" + AgentG);

            return new JsonObject
            {
                ["allowDelete"] = "false",
                ["agent"] = AgentG,
                ["cases"] = new JsonArray(cases.ToArray()),
            };
        }

        // The rows this fixture owns are removed before the first step, and the
        // removal is recorded as a step, so a replay clears the same ids.
        foreach (string agent in Agents)
        {
            Sql(
                "clear folders of " + agent,
                $"delete from inventoryfolders where agentID = '{agent}'");
            Sql(
                "clear items of " + agent,
                $"delete from inventoryitems where avatarID = '{agent}'");
        }
        Sql("clear the root-level item", $"delete from inventoryitems where parentFolderID = '{Zero}'");

        server.Start(false, false);
        JsonObject shardAllowed;
        JsonObject trustedGridAuth;
        JsonObject noDelete;
        JsonNode rows;
        try
        {
            Steps(Post, Sql);
            // The final rows are the state the steps leave behind, captured
            // before the records: the no-delete record writes Agent G's tree
            // under a second service with `AllowDelete = false`, and the Rust
            // replay runs the steps only, so the rows it compares against must
            // not include that record's writes. The no-delete record carries
            // Agent G's rows after each of its own cases instead. The two
            // read-only records leave the tables as the steps did.
            rows = Normalize(Snapshot(ado));
            shardAllowed = AllowedShard();
            trustedGridAuth = TrustedGridAuth();
            noDelete = NoDelete();
        }
        finally
        {
            server.Stop();
        }

        var json = JsonSerializer.Serialize(
            new
            {
                pin,
                backend = "sqlite",
                suite = "inventory",
                known_uuids = Known,
                steps,
                shard_allowed = shardAllowed,
                trusted_grid_auth = trustedGridAuth,
                no_delete = noDelete,
                rows,
            },
            new JsonSerializerOptions { WriteIndented = true }).ReplaceLineEndings("\n") + "\n";
        if (action == "generate")
        {
            Directory.CreateDirectory(Path.GetDirectoryName(path)!);
            File.WriteAllText(path, json);
        }
        else if (action != "verify" || File.ReadAllText(path) != json)
            throw new InvalidOperationException("inventory HTTP observations differ");
        Console.WriteLine("inventory: " + steps.Count + " steps match on sqlite");
        return 0;
    }

    /// The suite: the seeds, then every read method against them, then the
    /// dispatcher's own answers, then the write methods and the rows each of
    /// them leaves. The seeds are SQL because the trees must be in place before
    /// the first POST, and one seeded cell is one the store cannot write: the
    /// NULL-creator item.
    static void Steps(PostStep post, SqlStep sql)
    {
        // ---- the seeds ----
        Folder(sql, RootA, "My Inventory", 8, 1, AgentA, Zero);
        Folder(sql, ObjectsA, "Objects", 6, 1, AgentA, RootA);
        Folder(sql, EmptyA, "Empty Folder", 8, 0, AgentA, RootA);
        Folder(sql, ZeroTypeA, "Zero Type", 0, 0, AgentA, RootA);
        // The folder a narrowed TYPE reaches. `TYPE=255` is `FolderType.None`,
        // which the service queries as -1, and no unwider read finds this row:
        // without the narrowing the same request queries 255 and answers
        // nothing. The column is a `smallint`, so -1 is a row the store writes.
        Folder(sql, NegativeTypeA, "Negative Type", -1, 0, AgentA, RootA);
        Folder(sql, NullFolderA, "Null Holder", 8, 0, AgentA, RootA);
        Folder(sql, RootB1, "First Root", 8, 1, AgentB, Zero);
        Folder(sql, RootB2, "My Inventory", 8, 1, AgentB, Zero);
        Folder(sql, RootC1, "Alpha Root", 8, 1, AgentC, Zero);
        Folder(sql, RootC2, "Beta Root", 8, 1, AgentC, Zero);

        Item(sql, ItemNote, ObjectsA, AgentA, "Note", "A note", CreatorUuid, 1, 0, 0, 0, 0, 1700000000);
        Item(sql, ItemGesture, ObjectsA, AgentA, "Wave", "", OtherCreator + ";http://grid.example/;Wave Name", 21, 1, 1, 1, 1, 1700000001);
        Item(sql, ItemIdleGesture, ObjectsA, AgentA, "Idle", "", OtherCreator, 21, 0, 0, 0, 0, 1700000002);
        Item(sql, ItemFlaggedTexture, ObjectsA, AgentA, "Flagged", "", CreatorUuid, 1, 1, 0, 0, 0, 1700000003);
        Item(sql, ItemBlankDescription, ObjectsA, AgentA, "Blank", "\u00A0", CreatorUuid, 1, 0, 0, 0, 0, 1700000004);
        Item(sql, ItemMarkedName, ObjectsA, AgentA, "Tom & Jerry <>'\" é", "d&esc", CreatorUuid, 1, 0, 0, 0, 0, 1700000005);
        Item(sql, ItemTwoPartCreator, ObjectsA, AgentA, "Two", "", OtherCreator + ";http://grid.example/", 1, 0, 0, 0, 0, 1700000006);
        Item(sql, ItemEmptyCreator, ObjectsA, AgentA, "Empty", "", "", 1, 0, 0, 0, 0, 1700000007);
        Item(sql, ItemPermLow, ObjectsA, AgentA, "PermLow", "", CreatorUuid, 1, 0, 0, 26, 0, 1700000008, PermAsset);
        Item(sql, ItemPermHigh, ObjectsA, AgentA, "PermHigh", "", CreatorUuid, 1, 0, 0, 37, 0, 1700000009, PermAsset);
        Item(sql, ItemRootLevel, Zero, AgentA, "Root Item", "root", CreatorUuid, 1, 0, 0, 0, 0, 1700000010);
        Item(sql, ItemOfB, RootB1, AgentB, "B Item", "b", OtherCreator, 1, 0, 0, 0, 0, 1700000011);
        // The NULL creatorID row. The pin's store read throws an
        // ArgumentException on it, as the Rust store's row error does, and the
        // handler answers the Failure document for both. It sits in a folder no
        // content step reads, so only its own step sees it.
        sql(
            "seed the NULL creatorID item",
            "insert into inventoryitems (assetID, assetType, inventoryName, inventoryDescription, "
                + "inventoryNextPermissions, inventoryCurrentPermissions, invType, creatorID, "
                + "inventoryBasePermissions, inventoryEveryOnePermissions, salePrice, saleType, "
                + "creationDate, groupID, groupOwned, flags, inventoryID, parentFolderID, avatarID, "
                + "inventoryGroupPermissions, experienceID) values ("
                + $"'{CreatorUuid}', 1, 'Null Creator', '', 0, 0, 0, NULL, 0, 0, 0, 0, 1700000012, "
                + $"'{Zero}', 0, 0, '{ItemNullCreator}', '{NullFolderA}', '{AgentA}', 0, '{Zero}')",
            table: true);

        // ---- Q28e's write-agent seeds ----
        // These sit after the NULL-creator item's snapshot, so that step's table
        // stays the A–D rows Q28d recorded, and before the dispatcher, so the
        // reads still answer only A–D. E is fresh; CreateUserInventory creates
        // its whole tree.
        Folder(sql, RootF, "My Inventory", 8, 1, AgentF, Zero);
        Folder(sql, AnimF, "Animations", 20, 1, AgentF, RootF);
        Folder(sql, TexF, "Textures", 0, 1, AgentF, RootF);
        Folder(sql, ObjF, "Objects", 6, 1, AgentF, RootF);
        // G's tree, the AllowDelete record's, which no step touches.
        Folder(sql, RootG, "My Inventory", 8, 1, AgentG, Zero);
        Folder(sql, TrashG, "Trash", 14, 1, AgentG, RootG);
        Folder(sql, UnderTrashG, "Under Trash", 8, 1, AgentG, TrashG);
        Folder(sql, NormalG, "Normal", 8, 1, AgentG, RootG);
        Item(sql, ItemUnderTrashG, UnderTrashG, AgentG, "Trash Item", "", CreatorUuid, 1, 0, 0, 0, 0, 1700000200);
        Item(sql, ItemNormalG, NormalG, AgentG, "Normal Item", "", CreatorUuid, 1, 0, 0, 0, 0, 1700000201);
        Item(sql, LinkG, NormalG, AgentG, "Link", "", CreatorUuid, 24, 0, 0, 0, 0, 1700000202);
        Item(sql, LinkFolderG, NormalG, AgentG, "Link Folder", "", CreatorUuid, 25, 0, 0, 0, 0, 1700000203);
        // H's tree: trash and what is under it, a normal folder with a child
        // folder and an item each, and a three-deep chain under the root.
        Folder(sql, RootH, "My Inventory", 8, 1, AgentH, Zero);
        Folder(sql, TrashH, "Trash", 14, 1, AgentH, RootH);
        Folder(sql, UnderTrashH, "Under Trash", 8, 1, AgentH, TrashH);
        Item(sql, ItemUnderTrashH, UnderTrashH, AgentH, "Trash Item", "", CreatorUuid, 1, 0, 0, 0, 0, 1700000210);
        Folder(sql, NormalH, "Normal", 8, 1, AgentH, RootH);
        Item(sql, ItemNormalH, NormalH, AgentH, "Normal Item", "", CreatorUuid, 1, 0, 0, 0, 0, 1700000211);
        Folder(sql, NormalSubH, "Normal Sub", 8, 1, AgentH, NormalH);
        Item(sql, ItemNormalSubH, NormalSubH, AgentH, "Normal Sub Item", "", CreatorUuid, 1, 0, 0, 0, 0, 1700000212);
        Folder(sql, DeepOneH, "Deep One", 8, 1, AgentH, RootH);
        Item(sql, ItemDeepOneH, DeepOneH, AgentH, "Deep One Item", "", CreatorUuid, 1, 0, 0, 0, 0, 1700000213);
        Folder(sql, DeepTwoH, "Deep Two", 8, 1, AgentH, DeepOneH);
        Item(sql, ItemDeepTwoH, DeepTwoH, AgentH, "Deep Two Item", "", CreatorUuid, 1, 0, 0, 0, 0, 1700000214);
        Folder(sql, DeepThreeH, "Deep Three", 8, 1, AgentH, DeepTwoH);
        Item(sql, ItemDeepThreeH, DeepThreeH, AgentH, "Deep Three Item", "", CreatorUuid, 1, 0, 0, 0, 0, 1700000215);
        // I's tree: the root, a folder of each type the folder writes reach, a
        // plain folder and a destination, and the items the item writes reach.
        Folder(sql, RootI, "My Inventory", 8, 1, AgentI, Zero);
        Folder(sql, ObjI, "Objects", 6, 1, AgentI, RootI);
        Folder(sql, OutfitI, "Outfit", 47, 3, AgentI, RootI);
        Folder(sql, NoneI, "None Folder", -1, 2, AgentI, RootI);
        Folder(sql, PlainI, "Plain", 8, 1, AgentI, RootI);
        Folder(sql, DestI, "Destination", 8, 1, AgentI, RootI);
        Item(sql, ItemOneI, ObjI, AgentI, "One", "One description", "", 1, 0, 0, 0, 0, 1700000220);
        Item(sql, ItemTwoI, PlainI, AgentI, "Two", "", "", 1, 0, 0, 0, 0, 1700000221);
        Item(sql, LinkI, PlainI, AgentI, "Link", "", "", 24, 0, 0, 0, 0, 1700000222);
        Item(sql, LinkFolderI, PlainI, AgentI, "Link Folder", "", "", 25, 0, 0, 0, 0, 1700000223);
        Item(sql, ItemTwoPartCreatorI, ObjI, AgentI, "Two Part", "", OtherCreator + ";http://grid.example/", 1, 0, 0, 0, 0, 1700000224);
        Item(sql, ItemEmptyCreatorI, ObjI, AgentI, "Empty Creator", "", "", 1, 0, 0, 0, 0, 1700000225);
        Item(sql, ItemPlainCreatorI, ObjI, AgentI, "Plain Creator", "", OtherCreator, 1, 0, 0, 0, 0, 1700000226);
        // J's stray root-level folder, which is not named "My Inventory".
        Folder(sql, StrayJ, "Stray Root", 8, 1, AgentJ, Zero);
        // K's Lost And Found tree, the TB284 cases walk.
        Folder(sql, RootK, "My Inventory", 8, 1, AgentK, Zero);
        Folder(sql, LostK, "Lost And Found", 16, 1, AgentK, RootK);
        Folder(sql, UnderLostK, "Under Lost", 8, 1, AgentK, LostK);
        Item(sql, ItemUnderLostK, UnderLostK, AgentK, "Under Lost Item", "", CreatorUuid, 1, 0, 0, 0, 0, 1700000230);
        Folder(sql, UnderLostSubK, "Under Lost Sub", 8, 1, AgentK, UnderLostK);
        Item(sql, ItemUnderLostSubK, UnderLostSubK, AgentK, "Under Lost Sub Item", "", CreatorUuid, 1, 0, 0, 0, 0, 1700000231);
        Item(sql, ItemLostK, LostK, AgentK, "Lost Item", "", CreatorUuid, 1, 0, 0, 0, 0, 1700000232);

        // ---- the dispatcher ----
        post("no method", "PRINCIPAL=" + AgentA);
        post("unknown method", "METHOD=nope&PRINCIPAL=" + AgentA);
        post("empty body", "");
        post("whitespace body", "   ");
        post("method as a list", "METHOD%5B%5D=GETROOTFOLDER&PRINCIPAL=" + AgentA);
        // The byte order mark the pin's StreamReader skips: the body starts
        // with U+FEFF, which StringContent writes as EF BB BF.
        post("body with a byte order mark", "\uFEFFMETHOD=GETROOTFOLDER&PRINCIPAL=" + AgentA);
        post("shard refused", "METHOD=GETROOTFOLDER&PRINCIPAL=" + AgentA, shard: true);

        // ---- GETINVENTORYSKELETON ----
        post("skeleton of A", "METHOD=GETINVENTORYSKELETON&PRINCIPAL=" + AgentA);
        post("skeleton of D, who has none", "METHOD=GETINVENTORYSKELETON&PRINCIPAL=" + AgentD);
        post("skeleton with no principal", "METHOD=GETINVENTORYSKELETON");
        // The skeleton reads its principal with the UUID constructor, which
        // throws, so a bad value answers Failure and not the zero UUID.
        post("skeleton with a bad principal", "METHOD=GETINVENTORYSKELETON&PRINCIPAL=not-a-uuid");
        post("skeleton with a list principal", "METHOD=GETINVENTORYSKELETON&PRINCIPAL%5B%5D=" + AgentA);

        // ---- GETROOTFOLDER ----
        post("root of A", "METHOD=GETROOTFOLDER&PRINCIPAL=" + AgentA);
        // B's second root folder carries the name, so the name wins over the
        // first row the index answers.
        post("root of B prefers the name", "METHOD=GETROOTFOLDER&PRINCIPAL=" + AgentB);
        // C has two root folders and neither carries the name, so the first is
        // the answer.
        post("root of C takes the first", "METHOD=GETROOTFOLDER&PRINCIPAL=" + AgentC);
        post("root of D, who has none", "METHOD=GETROOTFOLDER&PRINCIPAL=" + AgentD);
        post("root with no principal", "METHOD=GETROOTFOLDER");
        post("root with a bad principal", "METHOD=GETROOTFOLDER&PRINCIPAL=not-a-uuid");

        // ---- GETFOLDERFORTYPE ----
        post("folder for type root", "METHOD=GETFOLDERFORTYPE&PRINCIPAL=" + AgentA + "&TYPE=8");
        post("folder for type object", "METHOD=GETFOLDERFORTYPE&PRINCIPAL=" + AgentA + "&TYPE=6");
        post("folder for type zero", "METHOD=GETFOLDERFORTYPE&PRINCIPAL=" + AgentA + "&TYPE=0");
        // A type that does not parse as an Int32 reads as 0, which is the type
        // of the Zero Type folder, so this answers that folder and not Failure.
        post("folder for a bad type", "METHOD=GETFOLDERFORTYPE&PRINCIPAL=" + AgentA + "&TYPE=abc");
        post("folder for a type A has none of", "METHOD=GETFOLDERFORTYPE&PRINCIPAL=" + AgentA + "&TYPE=14");
        // The handler casts the parsed Int32 to FolderType
        // (XInventoryInConnector.cs 303), which the pin's
        // UtopiaSkye.OpenMetaverse.Types 1.2.9 declares over sbyte, and the pin
        // compiles unchecked, so the value wraps to 8 bits and the service
        // sign-extends it again (XInventoryService.cs 415, 420). 264 and -248
        // are therefore FolderType.Root and answer the root folder without a
        // query at all, and 255 is FolderType.None, which the service queries
        // as -1 and the Negative Type folder carries. Each of the three answers
        // a document an implementation that passes the Int32 on answers empty,
        // and 255 also rules out a narrowing to an unsigned byte, which would
        // query 255 and find nothing.
        post("folder for a type that wraps to root", "METHOD=GETFOLDERFORTYPE&PRINCIPAL=" + AgentA + "&TYPE=264");
        post("folder for a type that wraps to root from below", "METHOD=GETFOLDERFORTYPE&PRINCIPAL=" + AgentA + "&TYPE=-248");
        post("folder for a type that wraps to -1", "METHOD=GETFOLDERFORTYPE&PRINCIPAL=" + AgentA + "&TYPE=255");
        post("folder with no type", "METHOD=GETFOLDERFORTYPE&PRINCIPAL=" + AgentA);
        post("folder with no principal", "METHOD=GETFOLDERFORTYPE&TYPE=8");
        // D has no root folder, so the lookup warns and answers nothing.
        post("folder of D, who has no root", "METHOD=GETFOLDERFORTYPE&PRINCIPAL=" + AgentD + "&TYPE=8");

        // ---- GETFOLDERCONTENT ----
        post("content of A's objects", "METHOD=GETFOLDERCONTENT&PRINCIPAL=" + AgentA + "&FOLDER=" + ObjectsA);
        post("content of A's root", "METHOD=GETFOLDERCONTENT&PRINCIPAL=" + AgentA + "&FOLDER=" + RootA);
        post("content of the empty folder", "METHOD=GETFOLDERCONTENT&PRINCIPAL=" + AgentA + "&FOLDER=" + EmptyA);
        // A folder that is not there answers the id that was asked for, version
        // zero and the principal as the owner, with empty lists.
        post("content of a missing folder", "METHOD=GETFOLDERCONTENT&PRINCIPAL=" + AgentA + "&FOLDER=cccccccc-cccc-4ccc-8ccc-cccccccccccd");
        // The zero folder is every root folder of every agent and every
        // root-level item, because the query is the parent alone.
        post("content of the zero folder", "METHOD=GETFOLDERCONTENT&PRINCIPAL=" + AgentA + "&FOLDER=" + Zero);
        post("content with a bad folder", "METHOD=GETFOLDERCONTENT&PRINCIPAL=" + AgentA + "&FOLDER=not-a-uuid");
        post("content with no folder", "METHOD=GETFOLDERCONTENT&PRINCIPAL=" + AgentA);
        post("content with no principal", "METHOD=GETFOLDERCONTENT&FOLDER=" + ObjectsA);

        // ---- GETMULTIPLEFOLDERSCONTENT ----
        post(
            "multiple content, count matches",
            "METHOD=GETMULTIPLEFOLDERSCONTENT&PRINCIPAL=" + AgentA + "&FOLDERS=" + RootA + "," + ObjectsA + "&COUNT=2");
        // Fewer ids than COUNT leaves the zero UUIDs, whose content the pin
        // fetches and answers under the zero key, the later fetch overwriting
        // the earlier one.
        post(
            "multiple content, count larger",
            "METHOD=GETMULTIPLEFOLDERSCONTENT&PRINCIPAL=" + AgentA + "&FOLDERS=" + RootA + "," + ObjectsA + "&COUNT=4");
        // A parseable id past COUNT writes past the end of the array, which is
        // the IndexOutOfRangeException the catch answers Failure for.
        post(
            "multiple content, count smaller",
            "METHOD=GETMULTIPLEFOLDERSCONTENT&PRINCIPAL=" + AgentA + "&FOLDERS=" + RootA + "," + ObjectsA + "&COUNT=1");
        // An id that does not parse leaves its slot at the zero UUID and takes
        // no part in that bound. On its own this step cannot tell the pin's
        // counter, which advances over every id and writes only a parseable one
        // (365-373, `i += 1` at 373 outside the `if` at 371), from a counter that
        // advanced only on a parse: with the bad id last both leave the same
        // array. The two below put a parseable id after it, so the slot the bad
        // id consumes decides the answer.
        post(
            "multiple content, an unparseable id",
            "METHOD=GETMULTIPLEFOLDERSCONTENT&PRINCIPAL=" + AgentA + "&FOLDERS=" + RootA + ",not-a-uuid&COUNT=2");
        // The bad id consumes slot 1, so the parseable id at index 2 writes past
        // the end of a length-2 array: the IndexOutOfRangeException the catch
        // answers Failure for. A counter that advanced only on a parse would
        // serve this one, with the two folders in slots 0 and 1.
        post(
            "multiple content, an unparseable id past the count",
            "METHOD=GETMULTIPLEFOLDERSCONTENT&PRINCIPAL=" + AgentA + "&FOLDERS=" + RootA + ",not-a-uuid," + ObjectsA + "&COUNT=2");
        // With room for three the same three ids answer a served document, and
        // the slot the bad id consumes decides which: the pin's array is the
        // root, the zero UUID and Objects, so the zero key sits between the two
        // real ones. A counter that advanced only on a parse would answer the
        // root, Objects and then the zero, a different document.
        post(
            "multiple content, an unparseable id between two folders",
            "METHOD=GETMULTIPLEFOLDERSCONTENT&PRINCIPAL=" + AgentA + "&FOLDERS=" + RootA + ",not-a-uuid," + ObjectsA + "&COUNT=3");
        post(
            "multiple content, a repeated key",
            "METHOD=GETMULTIPLEFOLDERSCONTENT&PRINCIPAL=" + AgentA + "&FOLDERS=" + ObjectsA + "," + ObjectsA + "&COUNT=2");
        post(
            "multiple content, the zero folder alone",
            "METHOD=GETMULTIPLEFOLDERSCONTENT&PRINCIPAL=" + AgentA + "&FOLDERS=" + Zero + "&COUNT=1");
        // A COUNT that does not parse reads as 0: with an empty FOLDERS the one
        // element does not parse either, so no slot is written and the result
        // set is empty, while a valid folder is a parseable id at index 0 of an
        // empty array and answers Failure.
        post(
            "multiple content with a bad count and empty folders",
            "METHOD=GETMULTIPLEFOLDERSCONTENT&PRINCIPAL=" + AgentA + "&FOLDERS=&COUNT=abc");
        post(
            "multiple content with a bad count and a folder",
            "METHOD=GETMULTIPLEFOLDERSCONTENT&PRINCIPAL=" + AgentA + "&FOLDERS=" + RootA + "&COUNT=abc");
        post(
            "multiple content with a negative count",
            "METHOD=GETMULTIPLEFOLDERSCONTENT&PRINCIPAL=" + AgentA + "&FOLDERS=" + RootA + "&COUNT=-1");
        post(
            "multiple content with no count",
            "METHOD=GETMULTIPLEFOLDERSCONTENT&PRINCIPAL=" + AgentA + "&FOLDERS=" + RootA);
        post(
            "multiple content with no folders",
            "METHOD=GETMULTIPLEFOLDERSCONTENT&PRINCIPAL=" + AgentA + "&COUNT=1");
        post(
            "multiple content with no principal",
            "METHOD=GETMULTIPLEFOLDERSCONTENT&FOLDERS=" + RootA + "&COUNT=1");
        // A FOLDERS list reads as the list's type name, which is not a uuid, so
        // the one slot stays at the zero UUID.
        post(
            "multiple content, folders as a list",
            "METHOD=GETMULTIPLEFOLDERSCONTENT&PRINCIPAL=" + AgentA + "&FOLDERS%5B%5D=" + RootA + "&COUNT=1");

        // ---- GETFOLDERITEMS ----
        post("items of A's objects", "METHOD=GETFOLDERITEMS&PRINCIPAL=" + AgentA + "&FOLDER=" + ObjectsA);
        post("items of the empty folder", "METHOD=GETFOLDERITEMS&PRINCIPAL=" + AgentA + "&FOLDER=" + EmptyA);
        // The principal is not read: B asking for A's folder answers A's items.
        post("items ignore the principal", "METHOD=GETFOLDERITEMS&PRINCIPAL=" + AgentB + "&FOLDER=" + ObjectsA);
        post("items of the zero folder", "METHOD=GETFOLDERITEMS&PRINCIPAL=" + AgentA + "&FOLDER=" + Zero);
        post("items with a bad folder", "METHOD=GETFOLDERITEMS&PRINCIPAL=" + AgentA + "&FOLDER=not-a-uuid");
        post("items with no folder", "METHOD=GETFOLDERITEMS&PRINCIPAL=" + AgentA);

        // ---- GETITEM ----
        post("item one", "METHOD=GETITEM&ID=" + ItemNote);
        post("a missing item", "METHOD=GETITEM&ID=cccccccc-cccc-4ccc-8ccc-cccccccccccd");
        post("item with a bad id", "METHOD=GETITEM&ID=not-a-uuid");
        // The principal is optional and not read: the item is answered for any
        // principal, and none at all for the two steps without the key.
        post("item with no principal", "METHOD=GETITEM&ID=" + ItemNote);
        post("item ignores the principal", "METHOD=GETITEM&PRINCIPAL=" + AgentB + "&ID=" + ItemOfB);
        post("item with no id", "METHOD=GETITEM&PRINCIPAL=" + AgentA);
        // The NULL creatorID row throws in the pin's store read, as the Rust
        // store's row error does, and both answer the Failure document.
        post("item with a NULL creator", "METHOD=GETITEM&ID=" + ItemNullCreator);
        // That read throws mid-row in the pin's DoQuery (SQLiteGenericTableHandler.cs
        // 208, the field assignment), and the reader it leaves open holds the item
        // connection's read lock on the file until a finalizer resets the
        // statement (TB285). Every write after this point would be answered
        // "database is locked" until that happens, and when it happens is the
        // garbage collector's, not the fixture's. The finalizer pass releases the
        // reader deterministically, so the write steps below record the pin's
        // answers to the writes and not answers to the lock; `service probe`'s
        // NULL-creator phase is the experiment that shows both halves.
        GC.Collect();
        GC.WaitForPendingFinalizers();
        GC.Collect();

        // ---- GETMULTIPLEITEMS ----
        post(
            "multiple items, found and missing",
            "METHOD=GETMULTIPLEITEMS&PRINCIPAL=" + AgentA + "&ITEMS=" + ItemNote + ",cccccccc-cccc-4ccc-8ccc-cccccccccccd");
        // A principal that is not a uuid answers the empty result set and not
        // Failure, which a missing principal does.
        post("multiple items with a bad principal", "METHOD=GETMULTIPLEITEMS&PRINCIPAL=not-a-uuid&ITEMS=" + ItemNote);
        post("multiple items with no principal", "METHOD=GETMULTIPLEITEMS&ITEMS=" + ItemNote);
        post("multiple items with empty items", "METHOD=GETMULTIPLEITEMS&PRINCIPAL=" + AgentA + "&ITEMS=");
        post("multiple items with no items key", "METHOD=GETMULTIPLEITEMS&PRINCIPAL=" + AgentA);
        // An id that does not parse reads as the zero UUID, which is no item,
        // so the slot answers NULL.
        post("multiple items with an unparseable id", "METHOD=GETMULTIPLEITEMS&PRINCIPAL=" + AgentA + "&ITEMS=not-a-uuid");
        post(
            "multiple items with a duplicate id",
            "METHOD=GETMULTIPLEITEMS&PRINCIPAL=" + AgentA + "&ITEMS=" + ItemNote + "," + ItemNote);

        // ---- GETFOLDER ----
        post("folder A's objects", "METHOD=GETFOLDER&ID=" + ObjectsA);
        post("a missing folder", "METHOD=GETFOLDER&ID=cccccccc-cccc-4ccc-8ccc-cccccccccccd");
        post("folder with no principal", "METHOD=GETFOLDER&ID=" + ObjectsA);
        post("folder ignores the principal", "METHOD=GETFOLDER&PRINCIPAL=" + AgentB + "&ID=" + RootA);
        post("folder with no id", "METHOD=GETFOLDER&PRINCIPAL=" + AgentA);

        // ---- GETACTIVEGESTURES ----
        // The flagged gesture of type 21 only: the idle gesture, the flagged
        // texture and another agent's items are not answered.
        post("gestures of A", "METHOD=GETACTIVEGESTURES&PRINCIPAL=" + AgentA);
        post("gestures of D, who has none", "METHOD=GETACTIVEGESTURES&PRINCIPAL=" + AgentD);
        post("gestures with a bad principal", "METHOD=GETACTIVEGESTURES&PRINCIPAL=not-a-uuid");

        // ---- GETASSETPERMISSIONS ----
        // The OR of the two rows' current permissions, and zero for an asset
        // the principal has none of.
        post("permissions of A's asset", "METHOD=GETASSETPERMISSIONS&PRINCIPAL=" + AgentA + "&ASSET=" + PermAsset);
        post("permissions of an asset A has none of", "METHOD=GETASSETPERMISSIONS&PRINCIPAL=" + AgentA + "&ASSET=" + CreatorUuid);
        post("permissions with a bad asset", "METHOD=GETASSETPERMISSIONS&PRINCIPAL=" + AgentA + "&ASSET=not-a-uuid");
        post("permissions with no asset", "METHOD=GETASSETPERMISSIONS&PRINCIPAL=" + AgentA);
        post("permissions with no principal", "METHOD=GETASSETPERMISSIONS&ASSET=" + PermAsset);

        // ---- CREATEUSERINVENTORY ----
        // The folders this call creates carry UUID.Random() ids, which differ
        // run to run, so every recorded table normalises them to
        // content-assigned placeholders (Normalize) and the file is
        // reproducible; the replay applies the same rule to its own rows.
        post("create inventory of E", "METHOD=CREATEUSERINVENTORY&PRINCIPAL=" + AgentE, tableAgent: AgentE);
        // The second call finds the root and every system folder the first
        // created, and answers false: true is the root folder's status only.
        post("create inventory of E again", "METHOD=CREATEUSERINVENTORY&PRINCIPAL=" + AgentE, tableAgent: AgentE);
        // F has a root and three of the system folders, so this creates the
        // other sixteen plus the Friends and All chain under the Calling Cards
        // folder it creates, and answers false: the root was there.
        post("create inventory of F", "METHOD=CREATEUSERINVENTORY&PRINCIPAL=" + AgentF, tableAgent: AgentF);
        // J's root-level folder is not named "My Inventory", and GetRootFolder
        // takes the first when none carries the name, so the nineteen are
        // created under it and the answer is false.
        post("create inventory of J", "METHOD=CREATEUSERINVENTORY&PRINCIPAL=" + AgentJ, tableAgent: AgentJ);
        // The principal is read with the UUID constructor, which throws, so a
        // missing key and a bad value both answer Failure.
        post("create inventory with no principal", "METHOD=CREATEUSERINVENTORY");
        post("create inventory with a bad principal", "METHOD=CREATEUSERINVENTORY&PRINCIPAL=not-a-uuid");

        // ---- ADDFOLDER ----
        // A new id under the root, type None: stored with the request's own
        // version, and the root's version goes up by one.
        post("add folder to I's root", FolderBody("ADDFOLDER", NewFolderI, "New Folder", AgentI, RootI), tableAgent: AgentI);
        // An id the table already carries is refused; the check is the folder id
        // alone, the owner not read.
        post("add folder with an existing id", FolderBody("ADDFOLDER", ObjI, "Objects Again", AgentI, RootI, type: "6"), tableAgent: AgentI);
        // A second folder of a type the root has is refused.
        post("add a second object folder", FolderBody("ADDFOLDER", RefusedFolderI, "Second Objects", AgentI, RootI, type: "6"), tableAgent: AgentI);
        // Type Root under the root: the root folder itself is the existing
        // system folder of that type, so it is refused.
        post("add a folder of type root", FolderBody("ADDFOLDER", RefusedFolderI, "Root Folder", AgentI, RootI, type: "8"), tableAgent: AgentI);
        // 264 narrows to 8 through the sbyte cast, so it is refused the same
        // way; an implementation that passes the int through queries 264, finds
        // nothing and stores the row.
        post("add a folder of a type that wraps to root", FolderBody("ADDFOLDER", RefusedFolderI, "Wrapped", AgentI, RootI, type: "264"), tableAgent: AgentI);
        // An owner with no root, and a type that needs one: refused. D has no
        // folders at this point; the step below gives it one, so this runs first.
        post("add a folder for an owner with no root", FolderBody("ADDFOLDER", RefusedFolderI, "No Root", AgentD, Zero, type: "6"), tableAgent: AgentD);
        // The same owner with 255 — None through the sbyte cast but a full
        // short at the entry check (`AddFolder` 516), so the root refusal still
        // applies and nothing is stored: `GetRootFolder` (369–388) answers null
        // for an owner with no root-level folder, its `//oops` fallback and all,
        // and this runs before the step below gives D one. A port that narrows
        // before the entry check sees None, skips the refusal and stores the row.
        post("add a folder with a type past a byte for an owner with no root", FolderBody("ADDFOLDER", RefusedFolderI, "Byte No Root", AgentD, Zero, type: "255"), tableAgent: AgentD);
        // Type None needs no root, so the same owner's None folder is stored.
        post("add a none folder for an owner with no root", FolderBody("ADDFOLDER", NoRootFolderD, "None Folder", AgentD, Zero), tableAgent: AgentD);
        // The parse refusals: a type that is not a short, a version past a
        // ushort, a missing name, an owner that is not uuid text, and a
        // list-valued type. Each answers Failure before the service is called.
        post("add folder with a bad type", FolderBody("ADDFOLDER", RefusedFolderI, "Bad Type", AgentI, RootI, type: "abc"), tableAgent: AgentI);
        post("add folder with an overflowing version", FolderBody("ADDFOLDER", RefusedFolderI, "Big Version", AgentI, RootI, version: "65536"), tableAgent: AgentI);
        post("add folder with no name", FolderBody("ADDFOLDER", RefusedFolderI, "", AgentI, RootI, omitName: true), tableAgent: AgentI);
        post("add folder with a bad owner", FolderBody("ADDFOLDER", RefusedFolderI, "Bad Owner", "not-a-uuid", RootI), tableAgent: AgentI);
        post("add folder with a list-valued type", FolderBody("ADDFOLDER", RefusedFolderI, "List Type", AgentI, RootI, listType: true), tableAgent: AgentI);
        // The id is read with the UUID constructor, which ignores a tail, so a
        // nul-terminated id stores the parsed uuid; TryParse would refuse it.
        post("add folder with a nul-terminated id", FolderBody("ADDFOLDER", NulIdFolderI + "%00", "Nul Id", AgentI, RootI), tableAgent: AgentI);
        // The name is cut to 64 UTF-16 units, and the cut lands between the
        // halves of an emoji pair: the lone high surrogate is stored as U+FFFD,
        // as TB82 records.
        post(
            "add folder with a name past 64 units",
            FolderBody("ADDFOLDER", LongNameFolderI, new string('x', 63) + "\U0001F600tail", AgentI, RootI),
            tableAgent: AgentI);
        // 255 again, from the other sides of the narrowing: under the root the
        // entry check sees the full short but the lookup narrows to None and
        // queries -1, which the root's None folders carry, so it is refused —
        // a port that passes the int through queries 255, finds nothing and
        // stores the row, and a port that narrows before the entry check skips
        // the refusal and stores it. Under a non-root parent the lookup is
        // skipped, so the row stores the request's full short: 255, not -1 —
        // the table pins the stored value, and `ConvertFromOpenSim` (834)
        // widens the full short into the row the same way.
        post("add a folder of a type that wraps to none under the root", FolderBody("ADDFOLDER", RefusedFolderI, "Wraps To None", AgentI, RootI, type: "255"), tableAgent: AgentI);
        post("add a folder with a type past a byte under a non-root parent, stored unwrapped", FolderBody("ADDFOLDER", PastByteFolderI, "Past Byte", AgentI, NewFolderI, type: "255"), tableAgent: AgentI);

        // ---- UPDATEFOLDER ----
        // The version leg: the request's version is at or above the stored one,
        // so the stored folder's own fields are stored with the new version and
        // the request's name, type and parent are discarded.
        post("update folder version up", FolderBody("UPDATEFOLDER", ObjI, "Renamed", AgentI, Zero, type: "0", version: "5"), tableAgent: AgentI);
        // A version below the stored one is refused.
        post("update folder with a lower version", FolderBody("UPDATEFOLDER", ObjI, "Renamed", AgentI, Zero, type: "0", version: "4"), tableAgent: AgentI);
        // An equal version is stored, the stored fields again.
        post("update folder with an equal version", FolderBody("UPDATEFOLDER", ObjI, "Renamed", AgentI, Zero, type: "0", version: "5"), tableAgent: AgentI);
        // A missing folder goes to AddFolder, whose checks run again: a new id
        // of type None is stored with the request's fields.
        post("update a missing folder", FolderBody("UPDATEFOLDER", UpdateNewI, "Updated Missing", AgentI, RootI, version: "3"), tableAgent: AgentI);
        // The same missing-folder path, but a type the root has is refused by
        // AddFolder's system-folder check.
        post(
            "update a missing folder of a type the root has",
            FolderBody("UPDATEFOLDER", UpdateSecondSystemI, "Second Objects", AgentI, RootI, type: "6", version: "1"),
            tableAgent: AgentI);
        // Both Outfit: the version leg is skipped, the version is floored at the
        // stored one, and the request's fields are stored.
        post("update an outfit folder, both outfit", FolderBody("UPDATEFOLDER", OutfitI, "Renamed Outfit", AgentI, RootI, type: "47", version: "0"), tableAgent: AgentI);
        // Both None: the same other leg.
        post("update a none folder, both none", FolderBody("UPDATEFOLDER", NoneI, "Renamed None", AgentI, RootI, type: "-1", version: "9"), tableAgent: AgentI);
        // The stored folder is Outfit and the request is not: the version leg,
        // so the stored fields — the name the previous step set — are stored
        // with the new version.
        post("update an outfit folder, request not outfit", FolderBody("UPDATEFOLDER", OutfitI, "X", AgentI, Zero, type: "6", version: "9"), tableAgent: AgentI);
        // A version that is not a ushort answers Failure; a version with a nul
        // tail answers the value, ushort.Parse trimming the trailing NUL.
        post("update folder with a bad version", FolderBody("UPDATEFOLDER", PlainI, "Bad", AgentI, RootI, version: "abc"), tableAgent: AgentI);
        post("update folder with a nul-terminated version", FolderBody("UPDATEFOLDER", PlainI, "Nul Version", AgentI, RootI, version: "1%00"), tableAgent: AgentI);

        // ---- MOVEFOLDER ----
        // No checks at all: the store's MoveFolder. The folder moves under
        // objects, and the old and the new parent's versions go up.
        post("move folder under objects", "METHOD=MOVEFOLDER&PRINCIPAL=" + AgentI + "&ID=" + PlainI + "&ParentID=" + ObjI, tableAgent: AgentI);
        // A missing parent: the folder moves under it anyway, and the missing
        // parent's increment matches nothing.
        post("move folder to a missing parent", "METHOD=MOVEFOLDER&PRINCIPAL=" + AgentI + "&ID=" + DestI + "&ParentID=" + MissingFolder, tableAgent: AgentI);
        // A missing folder: the store's Get answers false, and the answer is
        // Failure.
        post("move a missing folder", "METHOD=MOVEFOLDER&PRINCIPAL=" + AgentI + "&ID=" + MissingItem + "&ParentID=" + ObjI, tableAgent: AgentI);
        // The three keys are read with UUID.TryParse, so a parent that does not
        // parse is the zero UUID and the folder moves there, and a principal
        // that does not parse is the zero UUID and the move proceeds, the
        // principal not read by the service.
        post("move folder with a parent that does not parse", "METHOD=MOVEFOLDER&PRINCIPAL=" + AgentI + "&ID=" + NewFolderI + "&ParentID=not-a-uuid", tableAgent: AgentI);
        post("move folder with a principal that does not parse", "METHOD=MOVEFOLDER&PRINCIPAL=not-a-uuid&ID=" + DestI + "&ParentID=" + PlainI, tableAgent: AgentI);
        // A missing key is a throw, and answers Failure.
        post("move folder with no principal", "METHOD=MOVEFOLDER&ID=" + PlainI + "&ParentID=" + ObjI, tableAgent: AgentI);
        post("move folder with no id", "METHOD=MOVEFOLDER&PRINCIPAL=" + AgentI + "&ParentID=" + ObjI, tableAgent: AgentI);

        // ---- PURGEFOLDER ----
        // The walk's refusal answers false and writes nothing: NormalH is under
        // the root, not under trash.
        post("purge a normal folder", "METHOD=PURGEFOLDER&PRINCIPAL=" + AgentH + "&ID=" + NormalH, tableAgent: AgentH);
        // Under trash: the walk admits it, the item is deleted and the folder's
        // own row stays with its version up by one — purge deletes contents,
        // not the folder.
        post("purge the folder under trash", "METHOD=PURGEFOLDER&PRINCIPAL=" + AgentH + "&ID=" + UnderTrashH, tableAgent: AgentH);
        // A missing folder: the walk reads nothing, answers false, and the
        // answer is Failure. An id that does not parse is the zero UUID, and
        // the walk reads nothing there.
        post("purge a missing folder", "METHOD=PURGEFOLDER&PRINCIPAL=" + AgentH + "&ID=" + MissingItem, tableAgent: AgentH);
        post("purge with an id that does not parse", "METHOD=PURGEFOLDER&PRINCIPAL=" + AgentH + "&ID=not-a-uuid", tableAgent: AgentH);
        post("purge with no id", "METHOD=PURGEFOLDER&PRINCIPAL=" + AgentH, tableAgent: AgentH);

        // ---- DELETEFOLDERS on H ----
        // An id that does not parse in the list is skipped, and one that does
        // is purged and then deleted by its own id. UnderTrashH's item was
        // deleted by the purge above, so this deletes only the row.
        post(
            "delete folders with an unparseable id in the list",
            "METHOD=DELETEFOLDERS&PRINCIPAL=" + AgentH + "&FOLDERS%5B%5D=" + UnderTrashH + "&FOLDERS%5B%5D=not-a-uuid",
            tableAgent: AgentH);
        // ONLYIFTRASH absent is true: a folder under the root, not under trash,
        // is skipped by the walk, and the answer is still Success.
        post("delete a normal folder with only-if-trash absent", "METHOD=DELETEFOLDERS&PRINCIPAL=" + AgentH + "&FOLDERS%5B%5D=" + NormalH, tableAgent: AgentH);
        // ONLYIFTRASH=yes is not "0" or "false", so it is true, and the folder
        // is skipped the same way.
        post("delete a normal folder with ONLYIFTRASH=yes", "METHOD=DELETEFOLDERS&PRINCIPAL=" + AgentH + "&FOLDERS%5B%5D=" + NormalH + "&ONLYIFTRASH=yes", tableAgent: AgentH);
        // ONLYIFTRASH=0 is false: no walk, and the purge deletes the folder,
        // its child folder and each of their items.
        post("delete a normal folder with ONLYIFTRASH=0", "METHOD=DELETEFOLDERS&PRINCIPAL=" + AgentH + "&FOLDERS%5B%5D=" + NormalH + "&ONLYIFTRASH=0", tableAgent: AgentH);
        // A three-deep chain with ONLYIFTRASH=false: the purge recurses through
        // all three levels.
        post("delete the deep chain with ONLYIFTRASH=false", "METHOD=DELETEFOLDERS&PRINCIPAL=" + AgentH + "&FOLDERS%5B%5D=" + DeepOneH + "&ONLYIFTRASH=false", tableAgent: AgentH);
        // Trash itself: the walk admits it at the top, and the row is deleted.
        post("delete the trash folder itself", "METHOD=DELETEFOLDERS&PRINCIPAL=" + AgentH + "&FOLDERS%5B%5D=" + TrashH, tableAgent: AgentH);
        // A missing folder: the walk refuses it, it is skipped, and the answer
        // is still Success. A principal that does not parse is the zero UUID
        // and the delete proceeds; RootH is under the zero parent, so the walk
        // refuses it and it is skipped.
        post("delete a missing folder", "METHOD=DELETEFOLDERS&PRINCIPAL=" + AgentH + "&FOLDERS%5B%5D=" + MissingItem, tableAgent: AgentH);
        post("delete folders with a principal that does not parse", "METHOD=DELETEFOLDERS&PRINCIPAL=not-a-uuid&FOLDERS%5B%5D=" + RootH, tableAgent: AgentH);
        // A plain FOLDERS key is a string, and the cast to List<string> throws,
        // answering Failure; a missing FOLDERS key and a missing PRINCIPAL key
        // throw the same way.
        post("delete folders with FOLDERS as a plain key", "METHOD=DELETEFOLDERS&PRINCIPAL=" + AgentH + "&FOLDERS=" + RootH, tableAgent: AgentH);
        post("delete folders with no FOLDERS key", "METHOD=DELETEFOLDERS&PRINCIPAL=" + AgentH, tableAgent: AgentH);
        post("delete folders with no principal", "METHOD=DELETEFOLDERS&FOLDERS%5B%5D=" + RootH, tableAgent: AgentH);

        // ---- DELETEFOLDERS on K, the Lost And Found tree (TB284) ----
        // The default delete refuses a folder under Lost And Found: the walk's
        // Lost-And-Found test reads the starting folder, not the parent, so a
        // Lost And Found ancestor is never seen. The answer is still Success
        // (skipped) and the rows are unchanged. This is TB284, and the trash
        // folder above is the contrast — under trash the same walk admits.
        post("delete the folder under lost and found", "METHOD=DELETEFOLDERS&PRINCIPAL=" + AgentK + "&FOLDERS%5B%5D=" + UnderLostK, tableAgent: AgentK);
        // A list-valued ONLYIFTRASH is read as its type name, which is neither
        // "0" nor "false", so it is true and the folder is skipped the same way.
        post(
            "delete the folder under lost and found with a list-valued ONLYIFTRASH",
            "METHOD=DELETEFOLDERS&PRINCIPAL=" + AgentK + "&FOLDERS%5B%5D=" + UnderLostK + "&ONLYIFTRASH%5B%5D=x",
            tableAgent: AgentK);
        // Purging Lost And Found itself deletes the direct child folder rows,
        // but the recursive purge of each child is refused by the same bug,
        // leaving the children's items and sub-subfolders orphaned.
        post("delete the lost and found folder itself", "METHOD=DELETEFOLDERS&PRINCIPAL=" + AgentK + "&FOLDERS%5B%5D=" + LostK, tableAgent: AgentK);
        // An orphaned subfolder with ONLYIFTRASH=false: no walk, and its item
        // and its own row are deleted.
        post(
            "delete the orphaned subfolder with ONLYIFTRASH=false",
            "METHOD=DELETEFOLDERS&PRINCIPAL=" + AgentK + "&FOLDERS%5B%5D=" + UnderLostSubK + "&ONLYIFTRASH=false",
            tableAgent: AgentK);

        // ---- ADDITEM ----
        // The store's StoreItem, with no existence or folder check: an item for
        // a missing folder is stored, and its parent's version increment matches
        // nothing.
        post("add item to objects", ItemBody("ADDITEM", ItemAddedOne, ObjI, "Added One", AgentI), tableAgent: AgentI);
        post("add item to a missing folder", ItemBody("ADDITEM", ItemAddedTwo, MissingFolder, "Added Two", AgentI), tableAgent: AgentI);
        post("add item to the zero folder", ItemBody("ADDITEM", ItemAddedThree, Zero, "Added Three", AgentI), tableAgent: AgentI);
        // ExperienceID is the optional UUID.TryParse read: a value that parses
        // is stored, one that does not is the zero UUID, and an absent key is
        // the zero UUID too.
        post("add item with an experience id", ItemBody("ADDITEM", ItemAddedFour, ObjI, "Added Four", AgentI, experienceId: AddItemExperience), tableAgent: AgentI);
        post("add item with an experience id that does not parse", ItemBody("ADDITEM", ItemAddedFive, ObjI, "Added Five", AgentI, experienceId: "not-a-uuid"), tableAgent: AgentI);
        post("add item without the experience key", ItemBody("ADDITEM", ItemAddedSix, ObjI, "Added Six", AgentI), tableAgent: AgentI);
        // Flags is read with uint.Parse and stored as an int, so 4294967295
        // wraps to -1.
        post("add item with a flags value that wraps", ItemBody("ADDITEM", ItemAddedSeven, ObjI, "Added Seven", AgentI, flags: "4294967295"), tableAgent: AgentI);
        // The name is truncated to 64 UTF-16 units and the description to 128 by
        // the store, and a description that is empty or all whitespace is stored
        // as the empty string by the Description setter.
        post("add item with a name past 64 units", ItemBody("ADDITEM", ItemAddedEight, ObjI, new string('y', 70), AgentI), tableAgent: AgentI);
        post("add item with a description past 128 units", ItemBody("ADDITEM", ItemAddedNine, ObjI, "Added Nine", AgentI, description: new string('z', 140)), tableAgent: AgentI);
        post("add item with a whitespace description", ItemBody("ADDITEM", ItemAddedTen, ObjI, "Added Ten", AgentI, description: "   "), tableAgent: AgentI);
        // The asset id is read with the UUID constructor, which ignores a tail,
        // so a nul-terminated asset id stores the parsed uuid.
        post("add item with a nul-terminated asset id", ItemBody("ADDITEM", ItemAddedEleven, ObjI, "Added Eleven", AgentI, assetId: NulAssetI + "%00"), tableAgent: AgentI);
        // An existing id is replaced: the row is stored anew under the new
        // parent, and the new parent's version goes up.
        post("add item with an existing id, first", ItemBody("ADDITEM", ItemReplaceI, PlainI, "Replace", AgentI), tableAgent: AgentI);
        post("add item with an existing id, replace", ItemBody("ADDITEM", ItemReplaceI, ObjI, "Replaced", AgentI), tableAgent: AgentI);
        // The parse refusals: a sale type past a byte, a group owned that is not
        // a boolean, a missing Description key, and a list-valued asset id.
        post("add item with a sale type past a byte", ItemBody("ADDITEM", RefusedFolderI, ObjI, "Bad Sale", AgentI, saleType: "256"), tableAgent: AgentI);
        post("add item with a group owned that is not a boolean", ItemBody("ADDITEM", RefusedFolderI, ObjI, "Bad Group Owned", AgentI, groupOwned: "1"), tableAgent: AgentI);
        post("add item with no description", ItemBody("ADDITEM", RefusedFolderI, ObjI, "No Description", AgentI, omitDescription: true), tableAgent: AgentI);
        post("add item with a list-valued asset id", ItemBody("ADDITEM", RefusedFolderI, ObjI, "List Asset", AgentI, listAssetId: true), tableAgent: AgentI);

        // ---- UPDATEITEM ----
        // An item whose invariants all match: only the name changes, and the
        // parent's version goes up. The creator cell is the plain uuid, so the
        // retrieved identification and the request's agree.
        post("update item name", ItemBody("UPDATEITEM", ItemPlainCreatorI, ObjI, "Renamed", AgentI, creatorId: OtherCreator), tableAgent: AgentI);
        // A missing item: the warning and false, and Failure.
        post("update a missing item", ItemBody("UPDATEITEM", MissingItem, ObjI, "Missing", AgentI), tableAgent: AgentI);
        // A changed folder is an invariant: it is put back from the stored row,
        // and the name is still updated. The empty creator cell also trips the
        // comparison, the retrieved identification being null and the request's
        // the empty string, and the repair leaves the cell empty.
        post("update item changing folder", ItemBody("UPDATEITEM", ItemTwoI, ObjI, "Moved Attempt", AgentI), tableAgent: AgentI);
        // A changed InvType is an invariant, and is put back.
        post("update item changing inv type", ItemBody("UPDATEITEM", ItemAddedOne, ObjI, "Added One", AgentI, invType: "5"), tableAgent: AgentI);
        // A changed Owner is an invariant, and is put back.
        post("update item changing owner", ItemBody("UPDATEITEM", ItemAddedTwo, MissingFolder, "Added Two", AgentK), tableAgent: AgentI);
        // The four creator-invariant repairs, each storing a cell the retrieved
        // row did not carry or normalising the one it did.
        post("update item with an empty creator cell and an empty request creator", ItemBody("UPDATEITEM", ItemEmptyCreatorI, ObjI, "Empty Creator", AgentI), tableAgent: AgentI);
        post("update item with a creator id against an empty cell", ItemBody("UPDATEITEM", ItemEmptyCreatorI, ObjI, "Empty Creator", AgentI, creatorId: "abc"), tableAgent: AgentI);
        post("update item with an empty creator against a two-part cell", ItemBody("UPDATEITEM", ItemTwoPartCreatorI, ObjI, "Two Part", AgentI), tableAgent: AgentI);
        post("update item changing creator data only", ItemBody("UPDATEITEM", ItemPlainCreatorI, ObjI, "Renamed", AgentI, creatorId: OtherCreator, creatorData: ";extra"), tableAgent: AgentI);
        // A whitespace description is stored as the empty string, an ExperienceID
        // change is stored (not an invariant), and an AssetID change is stored.
        post("update item with a whitespace description", ItemBody("UPDATEITEM", ItemAddedFive, ObjI, "Added Five", AgentI, description: "   "), tableAgent: AgentI);
        post("update item changing experience id", ItemBody("UPDATEITEM", ItemAddedFive, ObjI, "Added Five", AgentI, experienceId: AddItemExperience), tableAgent: AgentI);
        post("update item changing asset id", ItemBody("UPDATEITEM", ItemAddedSix, ObjI, "Added Six", AgentI, assetId: OtherCreator), tableAgent: AgentI);
        // A sale type past a byte and an asset type that is not an int each
        // answer Failure before the service is called.
        post("update item with a sale type past a byte", ItemBody("UPDATEITEM", ItemAddedSeven, ObjI, "Added Seven", AgentI, saleType: "256"), tableAgent: AgentI);
        post("update item with a bad asset type", ItemBody("UPDATEITEM", ItemAddedSeven, ObjI, "Added Seven", AgentI, assetType: "abc"), tableAgent: AgentI);

        // ---- MOVEITEMS ----
        // One store move per item, no checks, and true for the whole call. The
        // principal is not read.
        post(
            "move items",
            "METHOD=MOVEITEMS&PRINCIPAL=" + AgentI + "&IDLIST%5B%5D=" + ItemOneI + "&IDLIST%5B%5D=" + ItemTwoI
                + "&DESTLIST%5B%5D=" + DestI + "&DESTLIST%5B%5D=" + PlainI,
            tableAgent: AgentI);
        // An id that does not parse consumes no destination slot, so every later
        // pair shifts one slot back: ItemAddedThree takes slot 1, PlainI, not
        // slot 2, DestI.
        post(
            "move items with an unparseable id",
            "METHOD=MOVEITEMS&PRINCIPAL=" + AgentI + "&IDLIST%5B%5D=" + ItemAddedOne + "&IDLIST%5B%5D=not-a-uuid&IDLIST%5B%5D=" + ItemAddedThree
                + "&DESTLIST%5B%5D=" + ObjI + "&DESTLIST%5B%5D=" + PlainI + "&DESTLIST%5B%5D=" + DestI,
            tableAgent: AgentI);
        // A destination that does not parse consumes its slot and adds nothing,
        // so only the first item moves.
        post(
            "move items with an unparseable destination",
            "METHOD=MOVEITEMS&PRINCIPAL=" + AgentI + "&IDLIST%5B%5D=" + ItemAddedFour + "&IDLIST%5B%5D=" + ItemAddedFive
                + "&DESTLIST%5B%5D=" + PlainI + "&DESTLIST%5B%5D=not-a-uuid",
            tableAgent: AgentI);
        // A destination slot the list does not reach is the IndexOutOfRangeException
        // the inner catch answers Failure for, and the items built so far are
        // discarded with it: neither item moves.
        post(
            "move items with a short destination list",
            "METHOD=MOVEITEMS&PRINCIPAL=" + AgentI + "&IDLIST%5B%5D=" + ItemAddedSix + "&IDLIST%5B%5D=" + ItemAddedSeven
                + "&DESTLIST%5B%5D=" + ObjI,
            tableAgent: AgentI);
        // IDLIST and DESTLIST are the (List<string>) casts and come first, so a
        // plain IDLIST, a missing DESTLIST, each answer Failure.
        post("move items with IDLIST as a plain key", "METHOD=MOVEITEMS&PRINCIPAL=" + AgentI + "&IDLIST=" + ItemAddedEight + "&DESTLIST%5B%5D=" + ObjI, tableAgent: AgentI);
        post("move items with no DESTLIST", "METHOD=MOVEITEMS&PRINCIPAL=" + AgentI + "&IDLIST%5B%5D=" + ItemAddedEight, tableAgent: AgentI);
        // A principal that does not parse is the zero UUID and the move
        // proceeds; a missing item's move answers false and is discarded; a
        // list that parses to no pairs moves nothing; an extra destination is
        // unused.
        post("move items with a principal that does not parse", "METHOD=MOVEITEMS&PRINCIPAL=not-a-uuid&IDLIST%5B%5D=" + LinkI + "&DESTLIST%5B%5D=" + ObjI, tableAgent: AgentI);
        post("move a missing item", "METHOD=MOVEITEMS&PRINCIPAL=" + AgentI + "&IDLIST%5B%5D=" + MissingItem + "&DESTLIST%5B%5D=" + ObjI, tableAgent: AgentI);
        post("move items with a list that parses to nothing", "METHOD=MOVEITEMS&PRINCIPAL=" + AgentI + "&IDLIST%5B%5D=not-a-uuid&DESTLIST%5B%5D=" + ObjI, tableAgent: AgentI);
        post("move items with an extra destination", "METHOD=MOVEITEMS&PRINCIPAL=" + AgentI + "&IDLIST%5B%5D=" + LinkFolderI + "&DESTLIST%5B%5D=" + DestI + "&DESTLIST%5B%5D=" + ObjI, tableAgent: AgentI);

        // ---- DELETEITEMS ----
        // One single-field delete per id, which is the field-list form's
        // dispatch and adds one to each affected folder's version: two items in
        // the same folder add two. The answer is true for the whole call
        // whatever the deletes did.
        post(
            "delete items",
            "METHOD=DELETEITEMS&PRINCIPAL=" + AgentI + "&ITEMS%5B%5D=" + ItemAddedEight + "&ITEMS%5B%5D=" + ItemAddedNine,
            tableAgent: AgentI);
        post("delete a missing item", "METHOD=DELETEITEMS&PRINCIPAL=" + AgentI + "&ITEMS%5B%5D=" + MissingItem, tableAgent: AgentI);
        post("delete items with an unparseable id", "METHOD=DELETEITEMS&PRINCIPAL=" + AgentI + "&ITEMS%5B%5D=" + LinkI + "&ITEMS%5B%5D=not-a-uuid", tableAgent: AgentI);
        post("delete items with ITEMS as a plain key", "METHOD=DELETEITEMS&PRINCIPAL=" + AgentI + "&ITEMS=" + LinkFolderI, tableAgent: AgentI);
        post("delete items with no ITEMS key", "METHOD=DELETEITEMS&PRINCIPAL=" + AgentI, tableAgent: AgentI);
        post("delete items with a principal that does not parse", "METHOD=DELETEITEMS&PRINCIPAL=not-a-uuid&ITEMS%5B%5D=" + LinkFolderI, tableAgent: AgentI);
        // The orphaned item the Lost And Found purge left behind: deleted by its
        // id, and its missing parent's increment matches nothing.
        post("delete the orphaned item", "METHOD=DELETEITEMS&PRINCIPAL=" + AgentK + "&ITEMS%5B%5D=" + ItemUnderLostK, tableAgent: AgentK);

        // ---- the duplicate-system-folder warning ----
        // WarnOnDuplicateSystemFolders (278-306) fires from CreateUserInventory
        // when the root's snapshot carries two folders of one type; Outfit (47)
        // is excluded, and the warning removes nothing and changes no answer,
        // so what the wire carries is the root's status and the rows: the
        // duplicate pair stays, and no second folder of the duplicated type is
        // created. The warning itself is a log line a fixture cannot carry;
        // docs/found/Q28e.md quotes the pin's beside this step.
        Folder(sql, DuplicateI, "Duplicate Objects", 6, 0, AgentI, RootI);
        post(
            "create inventory of I with a duplicate object folder",
            "METHOD=CREATEUSERINVENTORY&PRINCIPAL=" + AgentI,
            tableAgent: AgentI);
    }

    /// One folder row. The columns are the table's own names and the values the
    /// text the pin's store binds, so the row reads as one the store wrote.
    static void Folder(SqlStep sql, string id, string name, int type, int version, string agent, string parent)
    {
        sql(
            "seed folder " + name,
            "insert into inventoryfolders (folderName, type, version, folderID, agentID, parentFolderID) "
                + $"values ('{Escape(name)}', {type}, {version}, '{id}', '{agent}', '{parent}')");
    }

    /// One item row. The permissions arguments are the current permissions, the
    /// base permissions and the sale type; the rest are the defaults the pin's
    /// store writes.
    static void Item(
        SqlStep sql,
        string id,
        string parent,
        string agent,
        string name,
        string description,
        string creator,
        int assetType,
        int flags,
        int groupOwned,
        int currentPermissions,
        int saleType,
        int creationDate,
        string asset = null)
    {
        sql(
            "seed item " + name,
            "insert into inventoryitems (assetID, assetType, inventoryName, inventoryDescription, "
                + "inventoryNextPermissions, inventoryCurrentPermissions, invType, creatorID, "
                + "inventoryBasePermissions, inventoryEveryOnePermissions, salePrice, saleType, "
                + "creationDate, groupID, groupOwned, flags, inventoryID, parentFolderID, avatarID, "
                + "inventoryGroupPermissions, experienceID) values ("
                + $"'{asset ?? CreatorUuid}', {assetType}, '{Escape(name)}', '{Escape(description)}', "
                + $"0, {currentPermissions}, 0, '{Escape(creator)}', 0, 0, 0, {saleType}, {creationDate}, "
                + $"'{Zero}', {groupOwned}, {flags}, '{id}', '{parent}', '{agent}', 0, '{Zero}')");
    }

    /// A folder-write body: the six fields `BuildFolder` reads, in the pin's
    /// order, `ParentID` first and `ID` last. The uuid fields are constants or
    /// carry a `%00` tail the server must decode, so they go in raw; the name is
    /// the one text field and is escaped. `listType` makes `Type` a `name[]`
    /// key, which the cast to a short then throws on, and `omitName` leaves the
    /// `Name` key out, which `data["Name"]` throws on.
    static string FolderBody(
        string method,
        string id,
        string name,
        string owner,
        string parent,
        string type = "-1",
        string version = "0",
        bool listType = false,
        bool omitName = false)
    {
        return "METHOD=" + method
            + "&ParentID=" + parent
            + "&" + (listType ? "Type%5B%5D" : "Type") + "=" + type
            + "&Version=" + version
            + (omitName ? "" : "&Name=" + Enc(name))
            + "&Owner=" + owner
            + "&ID=" + id;
    }

    /// An item-write body: the twenty-one required fields `BuildItem` reads and
    /// the optional `ExperienceID`, which a null `experienceId` leaves out. The
    /// uuid fields go in raw and the text fields are escaped; `assetId` defaults
    /// to the creator uuid the seeded items carry, `listAssetId` makes `AssetID`
    /// a `name[]` key, and `omitDescription` leaves the `Description` key out.
    static string ItemBody(
        string method,
        string id,
        string folder,
        string name,
        string owner,
        string assetId = null,
        string assetType = "1",
        string creatorId = "",
        string creatorData = "",
        string description = "",
        string invType = "0",
        string flags = "0",
        string saleType = "0",
        string groupOwned = "false",
        string experienceId = null,
        bool omitDescription = false,
        bool listAssetId = false)
    {
        string body =
            "METHOD=" + method
            + (omitDescription ? "" : "&Description=" + Enc(description))
            + "&" + (listAssetId ? "AssetID%5B%5D" : "AssetID") + "=" + (assetId ?? CreatorUuid)
            + "&AssetType=" + assetType
            + "&Name=" + Enc(name)
            + "&Owner=" + owner
            + "&ID=" + id
            + "&InvType=" + invType
            + "&Folder=" + folder
            + "&CreatorId=" + Enc(creatorId)
            + "&CreatorData=" + Enc(creatorData)
            + "&NextPermissions=0"
            + "&CurrentPermissions=0"
            + "&BasePermissions=0"
            + "&EveryOnePermissions=0"
            + "&GroupPermissions=0"
            + "&GroupID=" + Zero
            + "&GroupOwned=" + groupOwned
            + "&SalePrice=0"
            + "&SaleType=" + saleType
            + "&Flags=" + flags
            + "&CreationDate=1700000000";
        if (experienceId != null)
            body += "&ExperienceID=" + experienceId;
        return body;
    }

    /// A form field's value, escaped. The uuid fields are not escaped because
    /// they are constants or carry a raw `%00` tail; the name and description
    /// are, so a space or an emoji survives the round trip through the body.
    static string Enc(string value) => Uri.EscapeDataString(value ?? "");

    /// Both tables as text, every column cast, read with an `ORDER BY` so the
    /// snapshot is the rows and not the engine's order. A NULL cell reads as
    /// the empty string, as the oracle's reader gives it. `agent` narrows the
    /// snapshot to one agent's rows — folders by `agentID`, items by `avatarID`
    /// — which is what a write step carries so the fixture stays the size of
    /// the effect. The agent is a constant of this file, so the `where` is
    /// built from it and not from request text.
    static JsonNode Snapshot(string ado, string agent = null)
    {
        var rows = new JsonObject();
        var folders = new JsonArray();
        string folderSql =
            FolderSelect + (agent == null ? "" : " where agentID = '" + agent + "'") + " order by folderID";
        foreach (JsonObject row in Read(ado, folderSql))
            folders.Add(row);
        rows["folders"] = folders;
        var items = new JsonArray();
        string itemSql =
            ItemSelect + (agent == null ? "" : " where avatarID = '" + agent + "'") + " order by inventoryID";
        foreach (JsonObject row in Read(ado, itemSql))
            items.Add(row);
        rows["items"] = items;
        return rows;
    }

    /// A recorded table with the generated uuids replaced by content-assigned
    /// placeholders, so the file is reproducible across runs. `CreateUserInventory`
    /// gives every folder it creates a `UUID.Random()` id, which differs run to
    /// run; a row carrying one of those ids is not one of `Known`, and records
    /// as `generated-NN` instead. The placeholders are assigned by sorting the
    /// generated folder rows by `(folderName, type, agentID)` ordinal — stable,
    /// because a created folder's name, type and agent do not change, and unique
    /// here, because the generated folders' names are distinct within an agent
    /// and the agent distinguishes agents — so the same folder takes the same
    /// placeholder in every snapshot it appears in, and a tie would mean two
    /// folders this rule cannot tell apart, which throws rather than guesses.
    /// Parent references are remapped through the same map. The rows are then
    /// put in canonical id order — folders by their canonical `folderID`, items
    /// by their canonical `inventoryID` — because the snapshot's own
    /// `order by folderID` sorts the raw ids, and a generated folder's raw id
    /// is random: the placeholders are stable, the raw row order is not.
    /// `tests/inventory_service.rs` applies the same rules to its own snapshots
    /// before comparing.
    static JsonNode Normalize(JsonNode table)
    {
        var known = new HashSet<string>(Known, StringComparer.Ordinal);
        var folders = (JsonArray)table["folders"]!.AsArray();
        var items = (JsonArray)table["items"]!.AsArray();

        var generated = new List<JsonObject>();
        foreach (JsonNode node in folders)
        {
            var row = (JsonObject)node;
            if (!known.Contains(row["folderID"]!.GetValue<string>()))
                generated.Add(row);
        }
        generated.Sort(PlaceholderOrder);
        for (int i = 1; i < generated.Count; i++)
        {
            if (PlaceholderOrder(generated[i - 1], generated[i]) == 0)
                throw new InvalidOperationException(
                    "two generated folders share a placeholder key; the normalisation is ambiguous");
        }
        var placeholders = new Dictionary<string, string>();
        for (int i = 0; i < generated.Count; i++)
            placeholders[generated[i]["folderID"]!.GetValue<string>()] =
                "generated-" + i.ToString("D2");

        string Canon(string value)
        {
            if (known.Contains(value))
                return value;
            if (placeholders.TryGetValue(value, out string placeholder))
                return placeholder;
            throw new InvalidOperationException(
                "uuid " + value + " is neither known nor a generated folder");
        }

        foreach (JsonNode node in folders)
        {
            var row = (JsonObject)node;
            row["folderID"] = Canon(row["folderID"]!.GetValue<string>());
            row["agentID"] = Canon(row["agentID"]!.GetValue<string>());
            row["parentFolderID"] = Canon(row["parentFolderID"]!.GetValue<string>());
        }
        foreach (JsonNode node in items)
        {
            var row = (JsonObject)node;
            foreach (string field in ItemUuidFields)
                row[field] = Canon(row[field]!.GetValue<string>());
        }

        // The canonical id order, not the statement's raw one. A generated
        // folder's raw id is a fresh random uuid, so the snapshot's own
        // `order by folderID` lists the rows in a different order every run
        // even though the placeholder numbers above are stable; the file would
        // differ between two runs of the same suite. The canonical ids are the
        // tables' primary keys, so this order is total, and the Rust replay
        // applies the same sort to its own snapshots. The sorted arrays are
        // built from fresh copies of the rows because a `JsonNode` lives in one
        // parent only, and these already live in the snapshot's arrays; every
        // value is text the snapshot's casts produced, so a copy is a copy of
        // the property values.
        table["folders"] = SortedCopy(folders, "folderID");
        table["items"] = SortedCopy(items, "inventoryID");
        return table;
    }

    /// The array's rows in canonical-`idField` order, each row a fresh copy of
    /// the text values it carries.
    static JsonArray SortedCopy(JsonArray rows, string idField)
    {
        var sorted = new JsonArray();
        foreach (JsonNode node in rows
            .OrderBy((JsonNode row) => ((JsonObject)row)[idField]!.GetValue<string>(), StringComparer.Ordinal))
        {
            var row = (JsonObject)node;
            var copy = new JsonObject();
            foreach (KeyValuePair<string, JsonNode> property in row)
                copy[property.Key] = JsonValue.Create<string>(property.Value.GetValue<string>());
            sorted.Add(copy);
        }
        return sorted;
    }

    static readonly string[] ItemUuidFields =
    {
        "assetID", "groupID", "inventoryID", "parentFolderID", "avatarID", "experienceID",
    };

    /// The order a generated folder's placeholder is assigned by: name, then
    /// type, then agent, each compared ordinal, so the order is the same on
    /// every run and matches the Rust replay's byte comparison. The generated
    /// folders' names are distinct within an agent and the agent distinguishes
    /// agents, so two never compare equal, and `Normalize` throws on a tie
    /// rather than guess.
    static int PlaceholderOrder(JsonObject x, JsonObject y)
    {
        int order = string.CompareOrdinal(
            x["folderName"]!.GetValue<string>(), y["folderName"]!.GetValue<string>());
        if (order != 0)
            return order;
        order = string.CompareOrdinal(x["type"]!.GetValue<string>(), y["type"]!.GetValue<string>());
        if (order != 0)
            return order;
        return string.CompareOrdinal(x["agentID"]!.GetValue<string>(), y["agentID"]!.GetValue<string>());
    }

    const string FolderSelect =
        "select cast(folderName as text) as folderName, cast(type as text) as type, "
        + "cast(version as text) as version, cast(folderID as text) as folderID, "
        + "cast(agentID as text) as agentID, cast(parentFolderID as text) as parentFolderID "
        + "from inventoryfolders";

    const string ItemSelect =
        "select cast(assetID as text) as assetID, cast(assetType as text) as assetType, "
        + "cast(inventoryName as text) as inventoryName, cast(inventoryDescription as text) as inventoryDescription, "
        + "cast(inventoryNextPermissions as text) as inventoryNextPermissions, "
        + "cast(inventoryCurrentPermissions as text) as inventoryCurrentPermissions, "
        + "cast(invType as text) as invType, cast(creatorID as text) as creatorID, "
        + "cast(inventoryBasePermissions as text) as inventoryBasePermissions, "
        + "cast(inventoryEveryOnePermissions as text) as inventoryEveryOnePermissions, "
        + "cast(salePrice as text) as salePrice, cast(saleType as text) as saleType, "
        + "cast(creationDate as text) as creationDate, cast(groupID as text) as groupID, "
        + "cast(groupOwned as text) as groupOwned, cast(flags as text) as flags, "
        + "cast(inventoryID as text) as inventoryID, cast(parentFolderID as text) as parentFolderID, "
        + "cast(avatarID as text) as avatarID, cast(inventoryGroupPermissions as text) as inventoryGroupPermissions, "
        + "cast(experienceID as text) as experienceID "
        + "from inventoryitems";

    static List<JsonObject> Read(string ado, string sql)
    {
        var rows = new List<JsonObject>();
        using var lite = new SQLiteConnection(ado);
        lite.Open();
        using var command = new SQLiteCommand(sql, lite);
        using var reader = command.ExecuteReader();
        while (reader.Read())
        {
            var row = new JsonObject();
            for (int index = 0; index < reader.FieldCount; index++)
                row[reader.GetName(index)] = reader.IsDBNull(index)
                    ? ""
                    : Convert.ToString(reader.GetValue(index), System.Globalization.CultureInfo.InvariantCulture) ?? "";
            rows.Add(row);
        }
        return rows;
    }

    static void Execute(string ado, string sql)
    {
        using var lite = new SQLiteConnection(ado);
        lite.Open();
        using var command = new SQLiteCommand(sql, lite);
        command.ExecuteNonQuery();
    }

    /// The committed schema fixture, which `cargo xtask inventory
    /// service-generate` names through `FERROAN_INVENTORY_SQLITE_DIR`. The pin's
    /// `SQLiteXInventoryData` does not migrate, so an empty file would leave the
    /// first read without its tables and this refuses rather than starting one.
    static string Prepare(List<string> temporary)
    {
        string directory = Environment.GetEnvironmentVariable("FERROAN_INVENTORY_SQLITE_DIR") ?? "";
        string committed = directory.Length == 0 ? "" : Path.Combine(directory, "XInventoryStore.db");
        if (committed.Length == 0 || !File.Exists(committed))
            throw new InvalidOperationException(
                "FERROAN_INVENTORY_SQLITE_DIR must name the directory holding the committed XInventoryStore.db");
        string file = Path.Combine(
            Path.GetTempPath(),
            "ferroan-inventory-" + Guid.NewGuid().ToString("N") + ".db");
        File.Copy(committed, file);
        temporary.Add(file);
        Console.WriteLine("sqlite: started from the committed XInventoryStore.db");
        return "Data Source=" + file + ";Version=3;Pooling=False;";
    }

    /// The ids are constants of this file and the names carry no quote; this
    /// keeps one stray apostrophe from becoming a syntax error instead of a
    /// failure.
    static string Escape(string value) => value.Replace("'", "''");

    static void TryDelete(string file)
    {
        try { File.Delete(file); } catch (IOException) { }
    }
}