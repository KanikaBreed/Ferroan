// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// The pinned Groups V2 connector's read half over HTTP, on one SQLite store.
//
// The seed rows are written through IGroupsData and IGridUserData before the
// server starts, so the Rust side seeds the same database through its own
// production write path and the two agree because Q33a's cross-read proved
// those agree, not because both were hand-fed the same numbers.
//
// Every step is one POST /groups exchange. The reply is kept as hex so the
// bytes are exact, and the status and content type with it.

using System.Net;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using Nini.Config;
using OpenMetaverse;
using OpenSim.Data;
using OpenSim.Framework.Servers.HttpServer;
using OpenSim.Groups;

static class GroupsServiceCases
{
    // Synthetic identifiers, as fixtures/group-memberships/seed.sql uses.
    const string East = "00000000-0000-4000-8000-00000000000a";
    const string West = "00000000-0000-4000-8000-00000000000b";
    const string Proxy = "00000000-0000-4000-8000-00000000000c";
    const string Bare = "00000000-0000-4000-8000-00000000000d";
    const string Unlisted = "00000000-0000-4000-8000-00000000000e";
    const string Wildcard = "00000000-0000-4000-8000-00000000000f";
    // The Everyone role is the zero UUID in every group, and a group with no
    // owners role names the zero UUID too. OpenMetaverse's `UUID.IsZero` is a
    // byte comparison, so a `4000-8000` spelling of zero is not zero: the first
    // recording of this fixture gave Proxy, Hidden and Sale an owner role of
    // that spelling, `GroupRules.PowersOf` matched the Everyone role against it
    // and answered `AllPowers` for all three.
    const string Everyone = "00000000-0000-0000-0000-000000000000";
    const string Land = "00000000-0000-4000-8000-000000000010";
    const string Owners = "00000000-0000-4000-8000-000000000020";
    const string Public = "00000000-0000-4000-8000-000000000030";
    /// <summary>East's ban role, whose `Powers` is exactly
    /// `GroupPowers.GroupBanAccess` and nothing else.</summary>
    const string Bans = "00000000-0000-4000-8000-000000000040";
    /// <summary>What `GetGroupMembers` reads as "do not check visibility" (328).</summary>
    const string ZeroAgent = "00000000-0000-0000-0000-000000000000";
    const string Member = "00000000-0000-4000-8000-000000000001";
    const string Owner = "00000000-0000-4000-8000-000000000002";
    const string Offline = "00000000-0000-4000-8000-000000000003";
    /// <summary>East's fourth member, who holds the Everyone role alone: the
    /// refused side of the `GETBANS` pair that pins `GroupBanAccess`.</summary>
    const string PlainMember = "00000000-0000-4000-8000-000000000004";
    const string Banned = "00000000-0000-4000-8000-000000000005";
    const string BannedToo = "00000000-0000-4000-8000-000000000006";
    /// <summary>East's fifth member, who holds Everyone and the ban role, so
    /// the ban role's bit is the only ability past Everyone the holder has.</summary>
    const string BanHolder = "00000000-0000-4000-8000-000000000007";
    const string Stranger = "00000000-0000-4000-8000-000000009999";
    const string Nobody = "00000000-0000-4000-8000-ffffffffffff";
    const string NoticeOne = "00000000-0000-4000-8000-0000000000a1";
    const string NoticeTwo = "00000000-0000-4000-8000-0000000000a2";
    const string NoticeWest = "00000000-0000-4000-8000-0000000000b1";
    const string Insignia = "00000000-0000-4000-8000-0000000000b2";
    const string Founder = "00000000-0000-4000-8000-000000000002";

    /// OpenMetaverse `GroupPowers.MemberVisible`, bit 47, read out of the
    /// `UtopiaSkye.OpenMetaverse` 1.2.9 assembly Tranquillity ships.
    const string MemberVisible = "140737488355328";

    /// OpenMetaverse `GroupPowers.GroupBanAccess`, bit 51, read out of the same
    /// assembly; the seed's Bans role carries exactly this value, and the pair
    /// of `GETBANS` steps below is answered only by a build whose bit is 51.
    const string GroupBanAccess = "2251799813685248";

    public static int Run(string action, string pin, uint port, string path)
    {
        string realm = Realm();
        string userRealm = UserRealm();

        string directory = Path.GetDirectoryName(Path.GetFullPath(path))!;
        JsonNode seed = JsonNode.Parse(File.ReadAllText(Path.Combine(directory, "seed.json")))
            ?? throw new InvalidOperationException("empty seed.json");

        // A temporary copy of each committed fixture, as the estate and
        // Experience oracle makes its own, and removed when this returns or
        // throws: the run that fails its comparison is the one most likely to
        // leave the copies behind, and 22 of them had accumulated in
        // .scratch/tmp before this. An environment variable overrides one with
        // a whole connection string, for a run against a database prepared
        // elsewhere, and an override names no file to remove.
        var copies = new List<string>();
        // Both connections are opened inside the `try`: `Connection`
        // records a copy's path and then copies it, and throws when the
        // fixture is missing or the copy fails, so a throw from the second
        // call would leave the first call's copy in `$TMPDIR` with no
        // cleanup entered to remove it.
        try
        {
            string ado = Connection(
                Environment.GetEnvironmentVariable("FERROAN_GROUPS_ADO"),
                Path.Combine(directory, "..", "db", "sqlite", "os_groups_Store.db"),
                copies);
            string userAdo = Connection(
                Environment.GetEnvironmentVariable("FERROAN_GROUPS_GRIDUSER_ADO"),
                Path.Combine(directory, "..", "db", "sqlite", "GridUserStore.db"),
                copies);

            var groups = new OpenSim.Data.SQLite.SQLiteGroupsData(ado, realm);
            var users = new OpenSim.Data.SQLite.SQLiteGridUserData(userAdo, userRealm);
            WriteSeed(groups, users, seed);

            List<JsonObject> steps = Exchange(port, ado, realm, userAdo, userRealm, Cases());

            var document = new { pin, backend = "sqlite", steps };
            string json = JsonSerializer.Serialize(document, new JsonSerializerOptions { WriteIndented = true })
                .ReplaceLineEndings("\n") + "\n";
            if (action == "generate")
            {
                Directory.CreateDirectory(directory);
                File.WriteAllText(path, json);
            }
            else if (File.ReadAllText(path).ReplaceLineEndings("\n") != json)
                throw new InvalidOperationException("groups HTTP observations differ");
            Console.WriteLine($"groups: {steps.Count} steps match on sqlite");
            return 0;
        }
        finally
        {
            RemoveCopies(copies);
        }
    }

    /// <summary>
    /// The three <c>GETMEMBERSHIP</c> bodies <c>fixtures/group-memberships</c>
    /// holds, regenerated at the pin (Q33d).
    /// </summary>
    /// <remarks>
    /// The request bytes are the ones <c>xtask/src/group_memberships.rs</c>
    /// checks the region sends, and the store is that harness's
    /// <c>seed.sql</c> applied to a copy of the committed
    /// <c>os_groups_Store</c> fixture after the plugin's own migration has run,
    /// so these are the pinned handler's replies to the same three requests the
    /// live comparison makes.
    /// </remarks>
    public static int RunMemberships(string action, string pin, uint port, string directory)
    {
        // The argument is the fixture directory itself, not a file in it, so
        // GetDirectoryName is not applied.
        string fixture = Directory.Exists(directory)
            ? Path.GetFullPath(directory)
            : Path.GetDirectoryName(Path.GetFullPath(directory))!;
        string sql = File.ReadAllText(Path.Combine(fixture, "seed.sql"));
        // As in Run: the copies are removed whether the bodies match or not,
        // and a mismatch throws out of the loop below.
        var copies = new List<string>();
        // Both connections are opened inside the `try`: `Connection`
        // records a copy's path and then copies it, and throws when the
        // fixture is missing or the copy fails, so a throw from the second
        // call would leave the first call's copy in `$TMPDIR` with no
        // cleanup entered to remove it.
        try
        {
            string ado = Connection(
                Environment.GetEnvironmentVariable("FERROAN_GROUPS_ADO"),
                Path.Combine(fixture, "..", "db", "sqlite", "os_groups_Store.db"),
                copies);
            string userAdo = Connection(
                Environment.GetEnvironmentVariable("FERROAN_GROUPS_GRIDUSER_ADO"),
                Path.Combine(fixture, "..", "db", "sqlite", "GridUserStore.db"),
                copies);

            // The constructor runs the os_groups_Store migration, which on the
            // committed fixture is a no-op. The seed lands after it and the
            // version must still read 2 on either side, so a column seed.sql
            // names that the migration dropped or renamed fails here rather
            // than quietly changing a body.
            _ = new OpenSim.Data.SQLite.SQLiteGroupsData(ado, Realm());
            RequireVersion(ado);
            Execute(ado, sql);
            RequireVersion(ado);
            _ = new OpenSim.Data.SQLite.SQLiteGridUserData(userAdo, UserRealm());

            List<JsonObject> steps = Exchange(
                port, ado, Realm(), userAdo, UserRealm(), MembershipCases());
            string[] names = ["member", "nonmember", "owner"];
            for (int i = 0; i < names.Length; i++)
            {
                byte[] reply = Convert.FromHexString(steps[i]["reply"].GetValue<string>());
                string file = Path.Combine(fixture, names[i] + ".xml");
                if (action == "generate")
                    File.WriteAllBytes(file, reply);
                else if (!File.ReadAllBytes(file).AsSpan().SequenceEqual(reply))
                    throw new InvalidOperationException(names[i] + ".xml differs from the pin");
            }
            Console.WriteLine($"groups: {names.Length} membership bodies match on sqlite at {pin}");
            return 0;
        }
        finally
        {
            RemoveCopies(copies);
        }
    }

    /// <summary>Start the pinned handler on a loopback server and send each case.</summary>
    static List<JsonObject> Exchange(uint port, string ado, string realm,
        string userAdo, string userRealm, (string, string)[] cases)
    {
        // GroupsServiceBase resolves StorageProvider through the pin's plugin
        // loader, which looks for the file beside the running assembly, so it
        // takes the built SQLite plugin's own path, as the estate oracle's does.
        string provider = typeof(OpenSim.Data.SQLite.SQLiteGroupsData).Assembly.Location;
        var config = new IniConfigSource();
        IConfig groupsSection = config.AddConfig("Groups");
        groupsSection.Set("StorageProvider", provider);
        groupsSection.Set("ConnectionString", ado);
        groupsSection.Set("Realm", realm);
        IConfig usersSection = config.AddConfig("GridUserService");
        usersSection.Set("StorageProvider", provider);
        usersSection.Set("ConnectionString", userAdo);
        usersSection.Set("Realm", userRealm);

        // The two-argument constructor is the one the pin's own store tests use:
        // the one-argument one starts a 24 hour cleanup timer.
        var service = new GroupsService(config, "Groups");
        var handler = new GroupsServicePostHandler(service, null!);

        var server = new BaseHttpServer(port) { ListenIPAddress = IPAddress.Loopback };
        server.AddStreamHandler(handler);
        server.Start(false, false);

        using var client = new HttpClient(new SocketsHttpHandler { UseProxy = false })
        {
            Timeout = TimeSpan.FromSeconds(20),
        };
        var steps = new List<JsonObject>();
        try
        {
            foreach ((string label, string body) in cases)
                steps.Add(Send(client, port, label, body));
        }
        finally
        {
            server.Stop();
            client.Dispose();
        }
        return steps;
    }

    static string Realm()
    {
        string realm = Environment.GetEnvironmentVariable("FERROAN_GROUPS_REALM");
        return string.IsNullOrEmpty(realm) ? "os_groups" : realm;
    }

    static string UserRealm()
    {
        string realm = Environment.GetEnvironmentVariable("FERROAN_GROUPS_GRIDUSER_REALM");
        return string.IsNullOrEmpty(realm) ? "GridUser" : realm;
    }

    /// <summary>The `os_groups_Store` version the committed fixture carries.</summary>
    const int GroupsStoreVersion = 2;

    static void RequireVersion(string ado)
    {
        using var connection = new System.Data.SQLite.SQLiteConnection(ado);
        connection.Open();
        using var command = connection.CreateCommand();
        command.CommandText = "select version from migrations where name = 'os_groups_Store'";
        object version = command.ExecuteScalar()
            ?? throw new InvalidOperationException("no os_groups_Store migration row");
        if (Convert.ToInt32(version) != GroupsStoreVersion)
            throw new InvalidOperationException(
                $"os_groups_Store is at version {version}, not {GroupsStoreVersion}");
    }

    /// <summary>
    /// `seed.sql`'s statements in order. The file holds no semicolon inside a
    /// literal and no comment but whole lines, so splitting on `;` is exact.
    /// </summary>
    static void Execute(string ado, string sql)
    {
        using var connection = new System.Data.SQLite.SQLiteConnection(ado);
        connection.Open();
        foreach (string chunk in sql.Split(';'))
        {
            var lines = new List<string>();
            foreach (string line in chunk.Split('\n'))
                if (!line.TrimStart().StartsWith("--"))
                    lines.Add(line);
            string statement = string.Join('\n', lines).Trim();
            if (statement.Length == 0)
                continue;
            using var command = connection.CreateCommand();
            command.CommandText = statement;
            command.ExecuteNonQuery();
        }
    }

    // The three agents fixtures/group-memberships/seed.sql seeds, in the order
    // xtask/src/group_memberships.rs names its cases. These are the all-zero
    // spelling Uuid::from_u128 gives, not the addon's 4000-8000 ids above.
    const string SeedMember = "00000000-0000-0000-0000-000000000001";
    const string SeedNonmember = "00000000-0000-0000-0000-000000000003";
    const string SeedOwner = "00000000-0000-0000-0000-000000000002";

    static (string, string)[] MembershipCases() =>
    [
        ("member", MembershipForm(SeedMember)),
        ("nonmember", MembershipForm(SeedNonmember)),
        ("owner", MembershipForm(SeedOwner)),
    ];

    /// <summary>
    /// The form the region's remote connector sends, which
    /// `xtask/src/group_memberships.rs` compares byte for byte.
    /// </summary>
    static string MembershipForm(string agent) =>
        $"AgentID={agent}&ALL=true&RequestingAgentID={ZeroAgent}&METHOD=GETMEMBERSHIP";

    static JsonObject Send(HttpClient client, uint port, string label, string body)
    {
        using var request = new HttpRequestMessage(HttpMethod.Post, "http://127.0.0.1:" + port + "/groups");
        request.Content = new StringContent(body, Encoding.UTF8, "application/x-www-form-urlencoded");
        using var response = client.Send(request);
        byte[] reply = response.Content.ReadAsByteArrayAsync().GetAwaiter().GetResult();
        return new JsonObject
        {
            ["label"] = label,
            ["method"] = "POST",
            ["target"] = "/groups",
            ["body"] = body,
            ["status"] = (int)response.StatusCode,
            ["contentType"] = response.Content.Headers.ContentType?.ToString() ?? "",
            ["reply"] = Convert.ToHexStringLower(reply),
        };
    }

    /// One POST /groups body per step: every read the connector answers, each
    /// with its hit and its miss, and the dispatcher's own paths.
    static (string, string)[] Cases() =>
    [
        // The dispatcher (GroupsServiceRobustConnector.cs 141-189, 196-251).
        ("no method", ""),
        ("empty body", "&"),
        ("unknown method", "METHOD=NOSUCHMETHOD&RequestingAgentID=" + Nobody),
        ("method a list", "METHOD[]=GETGROUP&RequestingAgentID=" + Nobody),
        ("method not first", "RequestingAgentID=" + Nobody + "&METHOD=GETGROUP&GroupID=" + East),
        // GETGROUP (297-328).
        ("getgroup by id", "METHOD=GETGROUP&RequestingAgentID=" + Nobody + "&GroupID=" + East),
        ("getgroup by name", "METHOD=GETGROUP&RequestingAgentID=" + Nobody + "&Name=East"),
        ("getgroup by name wildcard", "METHOD=GETGROUP&RequestingAgentID=" + Nobody + "&Name=Sale%20100%25"),
        ("getgroup id wins over name", "METHOD=GETGROUP&RequestingAgentID=" + Nobody + "&GroupID=" + West + "&Name=East"),
        ("getgroup missing", "METHOD=GETGROUP&RequestingAgentID=" + Nobody + "&GroupID=" + Nobody),
        ("getgroup name missing", "METHOD=GETGROUP&RequestingAgentID=" + Nobody + "&Name=NoSuchGroup"),
        ("getgroup neither key", "METHOD=GETGROUP&RequestingAgentID=" + Nobody),
        ("getgroup no requester", "METHOD=GETGROUP&GroupID=" + East),
        ("getgroup bad id", "METHOD=GETGROUP&RequestingAgentID=" + Nobody + "&GroupID=not-a-uuid"),
        ("getgroup braced id", "METHOD=GETGROUP&RequestingAgentID=" + Nobody + "&GroupID={" + East + "}"),
        ("getgroup id a list", "METHOD=GETGROUP&RequestingAgentID=" + Nobody + "&GroupID[]=" + East),
        // GETMEMBERSHIP (389-444).
        ("membership one", "METHOD=GETMEMBERSHIP&RequestingAgentID=" + Nobody + "&AgentID=" + Member + "&GroupID=" + East),
        ("membership active", "METHOD=GETMEMBERSHIP&RequestingAgentID=" + Nobody + "&AgentID=" + Member),
        ("membership active zero group", "METHOD=GETMEMBERSHIP&RequestingAgentID=" + Nobody + "&AgentID=" + Member + "&GroupID=" + Nobody),
        ("membership all", "METHOD=GETMEMBERSHIP&RequestingAgentID=" + Nobody + "&AgentID=" + Member + "&ALL=true"),
        ("membership all empty value", "METHOD=GETMEMBERSHIP&RequestingAgentID=" + Nobody + "&AgentID=" + Member + "&ALL="),
        ("membership all none", "METHOD=GETMEMBERSHIP&RequestingAgentID=" + Nobody + "&AgentID=" + Stranger + "&ALL=true"),
        ("membership none", "METHOD=GETMEMBERSHIP&RequestingAgentID=" + Nobody + "&AgentID=" + Stranger + "&GroupID=" + East),
        ("membership no agent", "METHOD=GETMEMBERSHIP&RequestingAgentID=" + Nobody),
        ("membership no requester", "METHOD=GETMEMBERSHIP&AgentID=" + Member),
        ("membership bad group", "METHOD=GETMEMBERSHIP&RequestingAgentID=" + Nobody + "&AgentID=" + Member + "&GroupID=nope"),
        // GETGROUPMEMBERS (446-479).
        ("members zero requester", "METHOD=GETGROUPMEMBERS&RequestingAgentID=" + Nobody + "&GroupID=" + East),
        ("members member requester", "METHOD=GETGROUPMEMBERS&RequestingAgentID=" + Member + "&GroupID=" + East),
        ("members outsider", "METHOD=GETGROUPMEMBERS&RequestingAgentID=" + Stranger + "&GroupID=" + East),
        // The zero requester is the pin's "do not check visibility", so it sees
        // every title although it is in no role.
        ("members zero agent", "METHOD=GETGROUPMEMBERS&RequestingAgentID=" + ZeroAgent + "&GroupID=" + East),
        ("members empty group", "METHOD=GETGROUPMEMBERS&RequestingAgentID=" + Nobody + "&GroupID=" + Bare),
        ("members missing group", "METHOD=GETGROUPMEMBERS&RequestingAgentID=" + Nobody + "&GroupID=" + Nobody),
        ("members no group", "METHOD=GETGROUPMEMBERS&RequestingAgentID=" + Nobody),
        // GETBANS (533-559).
        ("bans owner", "METHOD=GETBANS&RequestingAgentID=" + Owner + "&GroupID=" + East),
        ("bans member denied", "METHOD=GETBANS&RequestingAgentID=" + Member + "&GroupID=" + East),
        ("bans outsider denied", "METHOD=GETBANS&RequestingAgentID=" + Stranger + "&GroupID=" + East),
        ("bans empty group", "METHOD=GETBANS&RequestingAgentID=" + Owner + "&GroupID=" + West),
        ("bans missing group", "METHOD=GETBANS&RequestingAgentID=" + Owner + "&GroupID=" + Nobody),
        ("bans no group", "METHOD=GETBANS&RequestingAgentID=" + Owner),
        // The pair that pins `GroupPowers.GroupBanAccess` (bit 51) from both
        // sides: BanHolder holds East's Everyone and Bans roles and is answered
        // the ban list, PlainMember holds Everyone alone and is refused. The
        // holder is not the group's owners role, which answers AllPowers over
        // every bit, so a mirror whose bit is any other answers it the refusal
        // document; a mirror whose bit is 3 answers PlainMember the list.
        ("bans holder allowed", "METHOD=GETBANS&RequestingAgentID=" + BanHolder + "&GroupID=" + East),
        ("bans plain member denied", "METHOD=GETBANS&RequestingAgentID=" + PlainMember + "&GroupID=" + East),
        // GETGROUPROLES (580-611) and GETROLEMEMBERS (613-644).
        ("roles", "METHOD=GETGROUPROLES&RequestingAgentID=" + Nobody + "&GroupID=" + East),
        ("roles empty group", "METHOD=GETGROUPROLES&RequestingAgentID=" + Nobody + "&GroupID=" + Bare),
        ("roles missing group", "METHOD=GETGROUPROLES&RequestingAgentID=" + Nobody + "&GroupID=" + Nobody),
        ("roles no group", "METHOD=GETGROUPROLES&RequestingAgentID=" + Nobody),
        ("role members member", "METHOD=GETROLEMEMBERS&RequestingAgentID=" + Member + "&GroupID=" + East),
        ("role members outsider", "METHOD=GETROLEMEMBERS&RequestingAgentID=" + Stranger + "&GroupID=" + East),
        ("role members empty group", "METHOD=GETROLEMEMBERS&RequestingAgentID=" + Nobody + "&GroupID=" + Bare),
        ("role members missing group", "METHOD=GETROLEMEMBERS&RequestingAgentID=" + Nobody + "&GroupID=" + Nobody),
        // GETAGENTROLES (676-708).
        ("agent roles", "METHOD=GETAGENTROLES&RequestingAgentID=" + Nobody + "&GroupID=" + East + "&AgentID=" + Member),
        ("agent roles owner", "METHOD=GETAGENTROLES&RequestingAgentID=" + Nobody + "&GroupID=" + East + "&AgentID=" + Owner),
        ("agent roles none", "METHOD=GETAGENTROLES&RequestingAgentID=" + Nobody + "&GroupID=" + East + "&AgentID=" + Stranger),
        ("agent roles no agent", "METHOD=GETAGENTROLES&RequestingAgentID=" + Nobody + "&GroupID=" + East),
        ("agent roles bad group", "METHOD=GETAGENTROLES&RequestingAgentID=" + Nobody + "&GroupID=nope&AgentID=" + Member),
        // GETNOTICES (861-900).
        ("notices one", "METHOD=GETNOTICES&RequestingAgentID=" + Nobody + "&NoticeID=" + NoticeOne),
        ("notices one with attachment", "METHOD=GETNOTICES&RequestingAgentID=" + Nobody + "&NoticeID=" + NoticeTwo),
        ("notices one missing", "METHOD=GETNOTICES&RequestingAgentID=" + Nobody + "&NoticeID=" + Nobody),
        ("notices group", "METHOD=GETNOTICES&RequestingAgentID=" + Nobody + "&GroupID=" + East),
        ("notices group empty", "METHOD=GETNOTICES&RequestingAgentID=" + Nobody + "&GroupID=" + Bare),
        ("notices id wins over group", "METHOD=GETNOTICES&RequestingAgentID=" + Nobody + "&NoticeID=" + NoticeOne + "&GroupID=" + East),
        ("notices neither", "METHOD=GETNOTICES&RequestingAgentID=" + Nobody),
        ("notices no requester", "METHOD=GETNOTICES&GroupID=" + East),
        ("notices bad id", "METHOD=GETNOTICES&RequestingAgentID=" + Nobody + "&NoticeID=nope"),
        // FINDGROUPS (902-926), including the pin's missing else at 907.
        ("find groups by name", "METHOD=FINDGROUPS&RequestingAgentID=" + Nobody + "&Query=East"),
        ("find groups case", "METHOD=FINDGROUPS&RequestingAgentID=" + Nobody + "&Query=east"),
        ("find groups wildcard text", "METHOD=FINDGROUPS&RequestingAgentID=" + Nobody + "&Query=100%25"),
        ("find groups underscore", "METHOD=FINDGROUPS&RequestingAgentID=" + Nobody + "&Query=_off"),
        ("find groups quote", "METHOD=FINDGROUPS&RequestingAgentID=" + Nobody + "&Query=%27%20OR%20%271%27%3D%271"),
        ("find groups no hits", "METHOD=FINDGROUPS&RequestingAgentID=" + Nobody + "&Query=NoSuchGroup"),
        ("find groups empty query", "METHOD=FINDGROUPS&RequestingAgentID=" + Nobody + "&Query="),
        ("find groups no query", "METHOD=FINDGROUPS&RequestingAgentID=" + Nobody),
        ("find groups no requester", "METHOD=FINDGROUPS&Query=East"),
        ("find groups neither", "METHOD=FINDGROUPS"),
        ("find groups query a list", "METHOD=FINDGROUPS&RequestingAgentID=" + Nobody + "&Query[]=East"),
        // The `UUID(string)` constructor's acceptance, which `UUID.TryParse`
        // does not have. The pin builds every request id with `new UUID`
        // (GroupsServiceRobustConnector.cs 309, 400, 454, 541, 588, 621, 684,
        // 870 and 880), and the constructor reads a leading id out of a longer
        // text and ignores the rest, so each of these answers the record where
        // a strict parse answers the failure document. The last one is the
        // control: a leading tab is not U+0020, the constructor throws, and the
        // pin answers the failure document, so the rule these steps pin is not
        // "accept any text that contains an id".
        ("getgroup id trailing char", "METHOD=GETGROUP&RequestingAgentID=" + Nobody + "&GroupID=" + East + "x"),
        ("getgroup id trailing newline", "METHOD=GETGROUP&RequestingAgentID=" + Nobody + "&GroupID=" + East + "%0A"),
        ("getgroup id trailing crlf", "METHOD=GETGROUP&RequestingAgentID=" + Nobody + "&GroupID=" + East + "%0D%0A"),
        ("getgroup id uui form", "METHOD=GETGROUP&RequestingAgentID=" + Nobody + "&GroupID=" + East + ";http://grid.example/;East"),
        ("getgroup id leading space", "METHOD=GETGROUP&RequestingAgentID=" + Nobody + "&GroupID=%20" + East),
        ("getgroup id compact with tail", "METHOD=GETGROUP&RequestingAgentID=" + Nobody + "&GroupID=0000000000004000800000000000000ax"),
        ("getgroup id leading tab refused", "METHOD=GETGROUP&RequestingAgentID=" + Nobody + "&GroupID=%09" + East),
        ("notices id trailing char", "METHOD=GETNOTICES&RequestingAgentID=" + Nobody + "&NoticeID=" + NoticeOne + "x"),
        ("members id uui form", "METHOD=GETGROUPMEMBERS&RequestingAgentID=" + Member + "&GroupID=" + East + ";http://grid.example/;East"),
        ("bans id trailing newline", "METHOD=GETBANS&RequestingAgentID=" + Owner + "&GroupID=" + East + "%0A"),
    ];

    // ------------------------------------------------------------ the seed

    static void WriteSeed(IGroupsData groups, IGridUserData users, JsonNode seed)
    {
        foreach (JsonNode row in Array(seed["groups"]))
        {
            groups.StoreGroup(new GroupData
            {
                GroupID = UUID.Parse(Text(row, "group_id")),
                Data = Dict(row["data"]),
            });
        }
        foreach (JsonNode row in Array(seed["roles"]))
        {
            groups.StoreRole(new RoleData
            {
                GroupID = UUID.Parse(Text(row, "group_id")),
                RoleID = UUID.Parse(Text(row, "role_id")),
                Data = Dict(row["data"]),
            });
        }
        foreach (JsonNode row in Array(seed["membership"]))
        {
            groups.StoreMember(new MembershipData
            {
                GroupID = UUID.Parse(Text(row, "group_id")),
                PrincipalID = Text(row, "principal_id"),
                Data = Dict(row["data"]),
            });
        }
        foreach (JsonNode row in Array(seed["rolemembership"]))
        {
            groups.StoreRoleMember(new RoleMembershipData
            {
                GroupID = UUID.Parse(Text(row, "group_id")),
                RoleID = UUID.Parse(Text(row, "role_id")),
                PrincipalID = Text(row, "principal_id"),
            });
        }
        foreach (JsonNode row in Array(seed["principals"]))
        {
            groups.StorePrincipal(new PrincipalData
            {
                PrincipalID = Text(row, "principal_id"),
                ActiveGroupID = UUID.Parse(Text(row, "active_group_id")),
            });
        }
        foreach (JsonNode row in Array(seed["notices"]))
        {
            groups.StoreNotice(new NoticeData
            {
                GroupID = UUID.Parse(Text(row, "group_id")),
                NoticeID = UUID.Parse(Text(row, "notice_id")),
                Data = Dict(row["data"]),
            });
        }
        foreach (JsonNode row in Array(seed["bans"]))
        {
            groups.StoreBan(new BanData
            {
                GroupID = UUID.Parse(Text(row, "group_id")),
                PrincipalID = Text(row, "principal_id"),
                Data = Dict(row["data"]),
            });
        }
        foreach (JsonNode row in Array(seed["griduser"]))
        {
            users.Store(new GridUserData
            {
                UserID = Text(row, "user_id"),
                Data = Dict(row["data"]),
            });
        }
    }

    /// The connection string an override names, or a temporary copy of the
    /// committed fixture. The copy is never the fixture itself: the seed writes
    /// through it, and the fixture stays as it shipped. Every copy is recorded
    /// in `copies` so the caller can remove it; the path is recorded before the
    /// copy is made, so a `File.Copy` that fails still leaves nothing behind.
    static string Connection(string connection, string source, List<string> copies)
    {
        if (!string.IsNullOrEmpty(connection))
            return connection;
        if (!File.Exists(source))
            throw new InvalidOperationException("missing fixture " + source);
        string file = Path.GetTempFileName();
        copies.Add(file);
        File.Copy(source, file, true);
        return $"Data Source={file};Version=3;Pooling=False;";
    }

    /// Remove the temporary copies a run made. The idiom is the estate and
    /// Experience oracle's, which delete the one copy they make the same way:
    /// a file another process still holds must not turn a run that has already
    /// made its comparison into a failing one, so an `IOException` is dropped.
    /// On Linux an unlinked file a store has not closed yet is gone from the
    /// directory either way, which is what the run leaves behind to check.
    static void RemoveCopies(List<string> copies)
    {
        foreach (string file in copies)
        {
            try { File.Delete(file); } catch (IOException) { }
        }
        copies.Clear();
    }

    static JsonArray Array(JsonNode node) => node as JsonArray ?? [];

    static string Text(JsonNode node, string name) => node[name]!.GetValue<string>();

    static Dictionary<string, string> Dict(JsonNode node)
    {
        var dict = new Dictionary<string, string>();
        if (node is JsonObject fields)
        {
            foreach (KeyValuePair<string, JsonNode> pair in fields)
                dict[pair.Key] = pair.Value?.GetValue<string>() ?? "";
        }
        return dict;
    }
}
