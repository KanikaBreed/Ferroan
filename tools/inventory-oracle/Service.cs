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
using Nini.Config;
using OpenSim.Data.SQLite;
using OpenSim.Framework.Servers.HttpServer;
using OpenSim.Framework.ServiceAuth;
using OpenSim.Server.Handlers.Inventory;

/// One POST per step, and the reply the pin gave.
delegate string PostStep(string label, string body, bool shard = false, bool table = false);

/// One statement the fixture seeds. The service cannot write these rows: its
/// writes are P1.5e, and a NULL cell is one the store never writes.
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

    /// The four agents this fixture owns. A SQLite run starts from a fresh copy
    /// of the committed schema, so the clears delete nothing; they are recorded
    /// so a replay clears the same ids from a database another run left behind.
    static readonly string[] Agents = { AgentA, AgentB, AgentC, AgentD };

    public static int Run(string action, string pin, uint port, string path)
    {
        var temporary = new List<string>();
        string ado = Prepare(temporary);
        // The temporary database is deleted on every exit path, not only the
        // success path: the service constructor, the steps, the final snapshot
        // and the verify comparison can all throw, and `Program` catches and
        // returns 1, so a failing run would otherwise leave its copy behind.
        try
        {
            return RunSuite(action, pin, port, path, ado);
        }
        finally
        {
            foreach (string file in temporary)
                TryDelete(file);
        }
    }

    /// The suite itself, over the temporary connection string `Run` prepared.
    static int RunSuite(string action, string pin, uint port, string path, string ado)
    {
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

        string Post(string label, string body, bool shard = false, bool table = false)
        {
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
                step["table"] = Snapshot(ado);
            steps.Add(step);
            return Encoding.UTF8.GetString(reply);
        }

        void Sql(string label, string statement, bool table = false)
        {
            Execute(ado, statement);
            var step = new JsonObject { ["label"] = label, ["kind"] = "sql", ["sql"] = statement };
            if (table)
                step["table"] = Snapshot(ado);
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
        try
        {
            Steps(Post, Sql);
            // The two records run after every step and before the stop: the
            // flag is set on the config the steps' handler was built from, and
            // the handler is replaced rather than a second server started. The
            // trusted-grid record runs last of the two, from its own config
            // source, so the flag the first record left in `[Network]` cannot
            // reach the auth it builds.
            shardAllowed = AllowedShard();
            trustedGridAuth = TrustedGridAuth();
        }
        finally
        {
            server.Stop();
        }

        JsonNode rows = Snapshot(ado);
        var json = JsonSerializer.Serialize(
            new
            {
                pin,
                backend = "sqlite",
                suite = "inventory",
                steps,
                shard_allowed = shardAllowed,
                trusted_grid_auth = trustedGridAuth,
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
    /// dispatcher's own answers. The seeds are SQL because the handler's writes
    /// are P1.5e; every read answers what the pin answers, and the snapshot
    /// after the seeds and the one at the end show the reads wrote nothing.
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

    /// Both tables as text, every column cast, read with an `ORDER BY` so the
    /// snapshot is the rows and not the engine's order. A NULL cell reads as
    /// the empty string, as the oracle's reader gives it.
    static JsonNode Snapshot(string ado)
    {
        var rows = new JsonObject();
        var folders = new JsonArray();
        foreach (JsonObject row in Read(ado, FolderSelect))
            folders.Add(row);
        rows["folders"] = folders;
        var items = new JsonArray();
        foreach (JsonObject row in Read(ado, ItemSelect))
            items.Add(row);
        rows["items"] = items;
        return rows;
    }

    const string FolderSelect =
        "select cast(folderName as text) as folderName, cast(type as text) as type, "
        + "cast(version as text) as version, cast(folderID as text) as folderID, "
        + "cast(agentID as text) as agentID, cast(parentFolderID as text) as parentFolderID "
        + "from inventoryfolders order by folderID";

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
        + "from inventoryitems order by inventoryID";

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