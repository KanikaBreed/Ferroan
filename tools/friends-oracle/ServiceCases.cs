// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// The friends and mute-list suites: the pinned service and POST handler on a
// loopback BaseHttpServer, over SQLite, MySQL or PostgreSQL. Every observation
// is what the pin answers, including where the three backends disagree, so a
// port that answers one backend's shape fails here.

using System.Data;
using System.Data.SQLite;
using System.Globalization;
using System.Net;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using MySqlConnector;
using Nini.Config;
using Npgsql;
using OpenSim.Framework;
using OpenSim.Framework.Servers.HttpServer;
using OpenSim.Framework.ServiceAuth;
using OpenSim.Server.Base;
using OpenSim.Server.Handlers.Friends;
using OpenSim.Server.Handlers.GridUser;
using OpenSim.Services.EstateService;
using OpenSim.Services.Friends;

/// One POST per step, and the reply the pin gave. `table` records the rows as
/// they stand after the step; `clock` records the stamp the handler chose for
/// itself, so a replay can fix its own clock to the same second.
delegate string PostStep(string label, string body, bool shard = false, bool table = false, bool clock = false);

/// One statement the fixture seeds. The service cannot write these rows: a flag
/// that does not convert, an `Offered` of 1, a mute id that is not a uuid.
delegate void SqlStep(string label, string statement, bool table = false);

static class ServiceCases
{
    const string AgentA = "11111111-1111-4111-8111-111111111111";
    const string AgentB = "22222222-2222-4222-8222-222222222222";
    const string AgentC = "33333333-3333-4333-8333-333333333333";
    const string AgentD = "44444444-4444-4444-8444-444444444444";
    const string MuteA = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    const string MuteB = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";

    /// The stamp a fixture records for the one step whose stamp the clock chose.
    /// The clock's own number differs between two runs a second apart and
    /// `service-verify` compares whole files, so the run records this instead and
    /// replaces the measured one everywhere a snapshot carries it. Every stamp a
    /// step sends itself is one of 1700000000 to 1700000007 or 1700000009,
    /// never the recorded one, so the two cannot be confused.
    const int DefaultStamp = 1700000008;

    /// A Hypergrid id: a uuid, then the home grid and the name.
    /// `Util.ParseUniversalUserIdentifier` reads the head, and MySQL's prefix
    /// lookup finds a row a uuid lookup cannot.
    const string Hypergrid = AgentA + ";http://grid.example/;Name";

    /// The two ids that carry a LIKE metacharacter. MySQL escapes them at the
    /// pin; before TB47 was fixed it did not, and `%` matched every principal.
    const string Percent = AgentD + "%junk";
    const string Underscore = AgentD + "_junk";

    /// TB46's junk row: 37 characters whose first 36 are not a uuid, so
    /// `Util.ParseUniversalUserIdentifier` answers false and
    /// `FriendsService.GetFriends(string)` skips the row before it reads any
    /// column. The `Flags` column seeded beside it does not convert, and a
    /// port that reads the flags before the skip answers Failure for the whole
    /// lookup instead of the empty list. SQLite matches the text exactly and
    /// MySQL by prefix, so both store the row and both skip it; PostgreSQL
    /// parses the principal before it looks, finds nothing, and answers the
    /// same empty list for a different reason.
    const string Junk = "not-a-uuid-at-all-junk-principal-head";

    public static int Run(string suite, string mode, string action, string pin, uint port, string path)
    {
        string backend = mode == "service-mysql" ? "mysql" : mode == "service-postgres" ? "postgres" : "sqlite";
        bool friends = suite == "friends";
        string route = friends ? "/friends" : "/mutelist";
        var temporary = new List<string>();
        string ado;
        if (backend == "sqlite")
        {
            string file = Prepare(friends ? "FriendsStore.db" : "MuteListStore.db", temporary);
            ado = "Data Source=" + file + ";Version=3;Pooling=False;";
        }
        else
        {
            string variable = backend == "mysql" ? "FERROAN_FRIENDS_ADO_MYSQL" : "FERROAN_FRIENDS_ADO_POSTGRES";
            ado = Environment.GetEnvironmentVariable(variable) ?? "";
            if (ado.Length == 0)
                throw new InvalidOperationException("missing ADO connection for " + backend + " (" + variable + ")");
        }

        var config = new IniConfigSource();
        if (friends)
        {
            IConfig section = config.AddConfig("FriendsService");
            section.Set("LocalServiceModule", Provider(backend) + ":FriendsService");
            section.Set("StorageProvider", Provider(backend));
            section.Set("ConnectionString", ado);
            section.Set("Realm", "Friends");
        }
        else
        {
            IConfig section = config.AddConfig("MuteListService");
            section.Set("LocalServiceModule", Provider(backend) + ":MuteListService");
            IConfig database = config.AddConfig("DatabaseService");
            database.Set("StorageProvider", Provider(backend));
            database.Set("ConnectionString", ado);
        }

        var server = new BaseHttpServer(port) { ListenIPAddress = IPAddress.Loopback };
        if (friends)
        {
            var service = new FriendsService(config);
            server.AddStreamHandler(new FriendsServerPostHandler(service, ServiceAuth.Create(config, "FriendsService")));
        }
        else
        {
            var service = new MuteListService(config);
            server.AddStreamHandler(new MuteListServerPostHandler(service, ServiceAuth.Create(config, "MuteListService")));
        }
        // Both constructors above ran the pin's migration for the store.
        // PostgreSQL is case-sensitive once a name is quoted and the pin quotes
        // every column of these two tables, so the seed statements quote them
        // there and leave them plain for SQLite and MySQL.
        Func<string, string> quote = backend == "postgres"
            ? (string name) => "\"" + name + "\""
            : (string name) => name;
        var steps = new List<JsonObject>();
        using var client = new HttpClient(new SocketsHttpHandler { UseProxy = false }) { Timeout = TimeSpan.FromSeconds(10) };
        // The stamp the clock chose, which every snapshot from that step on
        // carries and the run replaces with `DefaultStamp` before it writes.
        string clockStamp = "";

        string Post(string label, string body, bool shard = false, bool table = false, bool clock = false)
        {
            int sampled = clock ? Util.UnixTimeSinceEpoch() : 0;
            using var request = new HttpRequestMessage(HttpMethod.Post, "http://127.0.0.1:" + port + route);
            request.Content = new StringContent(body, Encoding.UTF8, "application/x-www-form-urlencoded");
            if (shard)
                request.Headers.TryAddWithoutValidation("X-SecondLife-Shard", "fixture");
            using var response = client.Send(request);
            byte[] reply = response.Content.ReadAsByteArrayAsync().GetAwaiter().GetResult();
            var step = new JsonObject
            {
                ["label"] = label,
                ["kind"] = "post",
                ["route"] = route,
                ["body"] = body,
                ["shard"] = shard,
                ["status"] = (int)response.StatusCode,
                ["contentType"] = response.Content.Headers.ContentType?.ToString() ?? "",
                ["reply"] = Convert.ToHexStringLower(reply),
            };
            if (table || clock)
                step["table"] = Snapshot(backend, ado, friends);
            if (clock)
            {
                // The handler reads the clock itself, so the row's stamp is the
                // number this second holds. A step that crossed a second boundary
                // is not reproducible, so the run is rerun rather than recorded,
                // and the number that is recorded is `DefaultStamp`.
                string written = Stamp(step["table"], AgentA, MuteA, "Alpha");
                if (written.Length != 0)
                {
                    if (!int.TryParse(written, NumberStyles.Integer, CultureInfo.InvariantCulture, out int stamp)
                        || stamp != sampled)
                        throw new InvalidOperationException("the clock crossed a second during \"" + label + "\"; rerun");
                    clockStamp = written;
                }
                step["unix"] = DefaultStamp;
            }
            steps.Add(step);
            return Result(Encoding.UTF8.GetString(reply));
        }

        void Sql(string label, string statement, bool table = false)
        {
            Execute(backend, ado, statement);
            var step = new JsonObject { ["label"] = label, ["kind"] = "sql", ["sql"] = statement };
            if (table)
                step["table"] = Snapshot(backend, ado, friends);
            steps.Add(step);
        }

        // The rows this fixture owns are removed before the first step, and the
        // removal is recorded as a step, so a replay clears the same ids from a
        // MySQL or PostgreSQL database another run left behind.
        Clean(backend, ado, friends, steps);
        server.Start(false, false);

        try
        {
            if (friends)
                FriendSteps(Post, Sql, quote);
            else
                MuteSteps(Post, Sql, quote);
        }
        finally
        {
            server.Stop();
        }

        JsonArray rows = Snapshot(backend, ado, friends);
        // The measured stamp cannot be committed: two runs a second apart record
        // different numbers and `service-verify` compares whole files. Every
        // snapshot from that step on carries it, so each one gets `DefaultStamp`
        // in its place. What the step proves — the row carries the clock and not
        // a default — is the check inside `Post`, which ran before this.
        if (clockStamp.Length != 0)
        {
            foreach (JsonObject entry in steps)
                NormaliseStamp(entry, clockStamp);
            NormaliseStamp(rows, clockStamp);
        }
        var json = JsonSerializer.Serialize(
            new { pin, backend, suite, steps, rows },
            new JsonSerializerOptions { WriteIndented = true }).ReplaceLineEndings("\n") + "\n";
        if (action == "generate")
        {
            Directory.CreateDirectory(Path.GetDirectoryName(path)!);
            File.WriteAllText(path, json);
        }
        else if (action != "verify" || Canonicalised(File.ReadAllText(path)) != Canonicalised(json))
            throw new InvalidOperationException(suite + " HTTP observations differ");
        foreach (string file in temporary)
            TryDelete(file);
        Console.WriteLine(suite + ": " + steps.Count + " steps match on " + backend);
        return 0;
    }

    /// The friends suite: an empty table, then pairs, then the flags a row can
    /// carry, then the ids a principal can be written as, then the deletes.
    static void FriendSteps(PostStep post, SqlStep sql, Func<string, string> quote)
    {
        post("get friends of nobody", "METHOD=getfriends&PRINCIPALID=" + AgentA);
        post("get friends string of nobody", "METHOD=getfriends_string&PRINCIPALID=" + AgentA);
        post("no method", "PRINCIPALID=" + AgentA);
        post("unknown method", "METHOD=nope&PRINCIPALID=" + AgentA);
        post("missing principal", "METHOD=getfriends");
        post("missing principal string", "METHOD=getfriends_string");
        post("principal not a uuid", "METHOD=getfriends&PRINCIPALID=not-a-uuid");
        post("principal braced", "METHOD=getfriends&PRINCIPALID={" + AgentA + "}");
        post("principal uppercase", "METHOD=getfriends&PRINCIPALID=" + AgentA.ToUpperInvariant());
        post("principal 32 hex", "METHOD=getfriends&PRINCIPALID=11111111111141118111111111111111");
        post("principal with a leading space", "METHOD=getfriends&PRINCIPALID=%20" + AgentA);
        post("principal with a trailing space", "METHOD=getfriends&PRINCIPALID=" + AgentA + "%20");
        post("store the first pair", "METHOD=storefriend&PrincipalID=" + AgentA + "&Friend=" + AgentB + "&MyFlags=7", table: true);
        post("get the first pair", "METHOD=getfriends&PRINCIPALID=" + AgentA);
        post("get the first pair as text", "METHOD=getfriends_string&PRINCIPALID=" + AgentA);
        post("store the second pair", "METHOD=storefriend&PrincipalID=" + AgentB + "&Friend=" + AgentA + "&MyFlags=3", table: true);
        post("get after the second pair", "METHOD=getfriends&PRINCIPALID=" + AgentA);
        // The same principal written the ways a client may write it, now that a
        // row exists for a lookup to find. The first twelve steps run against an
        // empty table, where every spelling answers null whatever the parser does.
        post("get a braced principal", "METHOD=getfriends&PRINCIPALID={" + AgentA + "}");
        post("get an uppercase principal", "METHOD=getfriends&PRINCIPALID=" + AgentA.ToUpperInvariant());
        post("get a 32 hex principal", "METHOD=getfriends&PRINCIPALID=11111111111141118111111111111111");
        post("get a principal with a leading space", "METHOD=getfriends&PRINCIPALID=%20" + AgentA);
        post("get a principal with a trailing space", "METHOD=getfriends&PRINCIPALID=" + AgentA + "%20");
        post("get a 32 hex principal as text", "METHOD=getfriends_string&PRINCIPALID=11111111111141118111111111111111");
        // The spaces and tabs the steps above leave out, each recorded against a
        // row that exists: `UUID.TryParse` of the pinned
        // UtopiaSkye.OpenMetaverse.Types 1.2.9 skips leading ASCII spaces and
        // allows only ASCII spaces after the body, so a principal carrying a tab
        // or a letter stays `UUID.Zero` and answers null while the two-spaces and
        // space-pair spellings find the row. A port that trims every whitespace
        // character, or that accepts a tail, answers differently here. The flat
        // spelling with a trailing space is the last one, because the step above
        // records the flat spelling without one.
        post("get a principal with a space at each end", "METHOD=getfriends&PRINCIPALID=%20" + AgentA + "%20");
        post("get a principal with two spaces at each end", "METHOD=getfriends&PRINCIPALID=%20%20" + AgentA + "%20%20");
        post("get a principal with a trailing tab", "METHOD=getfriends&PRINCIPALID=" + AgentA + "%09");
        post("get a principal with a leading tab", "METHOD=getfriends&PRINCIPALID=%09" + AgentA);
        post("get a principal with a space and a letter", "METHOD=getfriends&PRINCIPALID=" + AgentA + "%20x");
        post("get a 32 hex principal with a trailing space", "METHOD=getfriends&PRINCIPALID=11111111111141118111111111111111%20");
        // One key twice, and the `name[]` form. `ServerUtils.ParseQueryString`
        // keeps the first value of a plain repeat (its `!ContainsKey` branch) and
        // builds a `List<string>` for a `[]` name, whose `ToString` is the list's
        // own type name; both reach the handler as a dictionary value.
        post("principal repeated", "METHOD=getfriends&PRINCIPALID=" + AgentB + "&PRINCIPALID=" + AgentC);
        post("principal as a list", "METHOD=getfriends&PRINCIPALID%5B%5D=" + AgentB + "&PRINCIPALID%5B%5D=" + AgentC);
        post("principal as a list, as text", "METHOD=getfriends_string&PRINCIPALID%5B%5D=" + AgentB);
        post("store the third pair without flags", "METHOD=storefriend&PrincipalID=" + AgentA + "&Friend=" + AgentC, table: true);
        post("get after the third pair", "METHOD=getfriends&PRINCIPALID=" + AgentA);
        post("store flags that do not parse", "METHOD=storefriend&PrincipalID=" + AgentA + "&Friend=" + AgentB + "&MyFlags=abc", table: true);
        post("get after flags that do not parse", "METHOD=getfriends&PRINCIPALID=" + AgentA);
        post("store flags that overflow", "METHOD=storefriend&PrincipalID=" + AgentA + "&Friend=" + AgentB + "&MyFlags=99999999999", table: true);
        // The integer spellings the friends handler reaches through
        // `Int32.TryParse` of the pinned runtime: only U+0009-U+000D and
        // U+0020 are whitespace, a NUL is accepted only at the end after
        // that whitespace, and a `MyFlags` that does not parse stores the
        // pre-set 0 rather than answering Failure. The non-breaking-space,
        // NUL-then-space and leading-NUL steps therefore store 0 and the
        // trailing-NUL and space-then-NUL steps store 7; a port that trims
        // every whitespace character, that refuses every NUL, or that strips
        // NULs and whitespace in the wrong order stores a different row here.
        post("store flags with a leading non-breaking space", "METHOD=storefriend&PrincipalID=" + AgentA + "&Friend=" + AgentB + "&MyFlags=%C2%A07", table: true);
        post("store flags with a trailing NUL", "METHOD=storefriend&PrincipalID=" + AgentA + "&Friend=" + AgentB + "&MyFlags=7%00", table: true);
        post("store flags with a space then a NUL", "METHOD=storefriend&PrincipalID=" + AgentA + "&Friend=" + AgentB + "&MyFlags=7%20%00", table: true);
        post("store flags with a NUL then a space", "METHOD=storefriend&PrincipalID=" + AgentA + "&Friend=" + AgentB + "&MyFlags=7%00%20", table: true);
        post("store flags with a leading NUL", "METHOD=storefriend&PrincipalID=" + AgentA + "&Friend=" + AgentB + "&MyFlags=%007", table: true);
        post("get after the whitespace and NUL flags", "METHOD=getfriends&PRINCIPALID=" + AgentA);
        sql("seed a flag that does not convert", $"update Friends set {quote("Flags")} = 'abc' where {quote("PrincipalID")} = '{AgentA}' and {quote("Friend")} = '{AgentC}'");
        post("get a flag that does not convert", "METHOD=getfriends&PRINCIPALID=" + AgentA);
        post("get a flag that does not convert as text", "METHOD=getfriends_string&PRINCIPALID=" + AgentA);
        sql("seed a flag that overflows", $"update Friends set {quote("Flags")} = '99999999999' where {quote("PrincipalID")} = '{AgentA}' and {quote("Friend")} = '{AgentC}'");
        post("get a flag that overflows", "METHOD=getfriends&PRINCIPALID=" + AgentA);
        sql("seed a blank flag", $"update Friends set {quote("Flags")} = '' where {quote("PrincipalID")} = '{AgentA}' and {quote("Friend")} = '{AgentC}'");
        post("get a blank flag", "METHOD=getfriends&PRINCIPALID=" + AgentA);
        // A group separator in the column. `Convert.ToInt32` refuses it under both
        // cultures the oracle records — .NET 10 answers `FormatException` for
        // "1,024" — so this answers Failure like 'abc' does, and the reply cannot
        // show which of the two the pin threw.
        sql("seed a grouped flag", $"update Friends set {quote("Flags")} = '1,024' where {quote("PrincipalID")} = '{AgentA}' and {quote("Friend")} = '{AgentC}'");
        post("get a grouped flag", "METHOD=getfriends&PRINCIPALID=" + AgentA);
        post("get a grouped flag as text", "METHOD=getfriends_string&PRINCIPALID=" + AgentA);
        // The same whitespace rule on database text: `Convert.ToInt32` of
        // the pinned runtime refuses a non-breaking space, so this row
        // answers Failure like the grouped and 'abc' flags do, and a port
        // that trims every whitespace character reads 7 here. The seed is
        // literal text in the statement on all three backends.
        sql("seed a flag with a leading non-breaking space", $"update Friends set {quote("Flags")} = '{(char)0x00A0}7' where {quote("PrincipalID")} = '{AgentA}' and {quote("Friend")} = '{AgentC}'");
        post("get a flag with a leading non-breaking space", "METHOD=getfriends&PRINCIPALID=" + AgentA);
        post("get a flag with a leading non-breaking space as text", "METHOD=getfriends_string&PRINCIPALID=" + AgentA);
        sql("seed an offered row", $"update Friends set {quote("Offered")} = '1' where {quote("PrincipalID")} = '{AgentA}' and {quote("Friend")} = '{AgentB}'", table: true);
        post("get the offered row", "METHOD=getfriends&PRINCIPALID=" + AgentA);
        post("store over the offered row", "METHOD=storefriend&PrincipalID=" + AgentA + "&Friend=" + AgentB + "&MyFlags=7", table: true);
        post("get after storing over the offered row", "METHOD=getfriends&PRINCIPALID=" + AgentA);
        post("store a hypergrid row", "METHOD=storefriend&PrincipalID=" + Uri.EscapeDataString(Hypergrid) + "&Friend=" + AgentC + "&MyFlags=5", table: true);
        post("get the hypergrid id as text", "METHOD=getfriends_string&PRINCIPALID=" + Uri.EscapeDataString(Hypergrid));
        post("get the bare uuid as text", "METHOD=getfriends_string&PRINCIPALID=" + AgentA, table: true);
        post("get the bare uuid", "METHOD=getfriends&PRINCIPALID=" + AgentA);
        post("store the plain prefix row", "METHOD=storefriend&PrincipalID=" + AgentD + "&Friend=" + AgentA + "&MyFlags=1", table: true);
        post("store a percent principal", "METHOD=storefriend&PrincipalID=" + Uri.EscapeDataString(Percent) + "&Friend=" + AgentA + "&MyFlags=1", table: true);
        post("store an underscore principal", "METHOD=storefriend&PrincipalID=" + Uri.EscapeDataString(Underscore) + "&Friend=" + AgentB + "&MyFlags=1", table: true);
        post("get the prefix as text", "METHOD=getfriends_string&PRINCIPALID=" + AgentD);
        post("get the percent prefix as text", "METHOD=getfriends_string&PRINCIPALID=" + AgentD + "%25");
        post("get the underscore prefix as text", "METHOD=getfriends_string&PRINCIPALID=" + AgentD + "%5F");
        // TB46's skip, observed. The junk row is stored through the handler
        // like any other, then its `Flags` is seeded to text that does not
        // convert, and the string lookup asks for it. The pin skips the row
        // before it reads any column, so the answer is the empty list and not
        // Failure; a port that reads the flags first answers Failure here. The
        // row stays in the table to the end, and the snapshots after it carry it.
        post("store a junk principal", "METHOD=storefriend&PrincipalID=" + Uri.EscapeDataString(Junk) + "&Friend=" + AgentA + "&MyFlags=9", table: true);
        sql("seed a junk flag that does not convert", $"update Friends set {quote("Flags")} = 'abc' where {quote("PrincipalID")} = '{Junk}' and {quote("Friend")} = '{AgentA}'");
        post("get the junk principal as text", "METHOD=getfriends_string&PRINCIPALID=" + Uri.EscapeDataString(Junk));
        post("delete the third pair", "METHOD=deletefriend&PRINCIPALID=" + AgentA + "&FRIEND=" + AgentC, table: true);
        post("delete a pair that is gone", "METHOD=deletefriend&PRINCIPALID=" + AgentA + "&FRIEND=" + AgentC, table: true);
        post("delete by text", "METHOD=deletefriend_string&PRINCIPALID=" + AgentA + "&FRIEND=" + AgentB, table: true);
        post("get after the deletes", "METHOD=getfriends&PRINCIPALID=" + AgentA);
        post("delete with a principal that is not a uuid, as text", "METHOD=deletefriend_string&PRINCIPALID=not-a-uuid&FRIEND=" + AgentB, table: true);
        post("delete with a principal that is not a uuid", "METHOD=deletefriend&PRINCIPALID=not-a-uuid&FRIEND=" + AgentB, table: true);
        post("store an empty friend", "METHOD=storefriend&PrincipalID=" + AgentC + "&Friend=&MyFlags=2", table: true);
        post("get the empty friend", "METHOD=getfriends&PRINCIPALID=" + AgentC);
        post("delete the empty friend", "METHOD=deletefriend_string&PRINCIPALID=" + AgentC + "&FRIEND=", table: true);
        // A delete with no `FRIEND` key at all. The handler defaults the friend to
        // the empty string, all three plugins delete on an exact match and return
        // true without looking at the row count, so every backend answers Success
        // and the table is untouched.
        post("delete with no friend", "METHOD=deletefriend&PRINCIPALID=" + AgentA, table: true);
        post("delete with no friend, as text", "METHOD=deletefriend_string&PRINCIPALID=" + AgentA, table: true);
        post("shard refused", "METHOD=getfriends&PRINCIPALID=" + AgentA, true);
        post("empty body", "");
    }

    /// The mute-list suite. The list is a text block and a crc, so the crc round
    /// trip and a second mute of one agent are the two cases a port gets wrong.
    static void MuteSteps(PostStep post, SqlStep sql, Func<string, string> quote)
    {
        post("get with no mutes", "METHOD=get&agentid=" + AgentA + "&mutecrc=0");
        post("get with no crc", "METHOD=get&agentid=" + AgentA);
        post("get with no agent", "METHOD=get&mutecrc=0");
        post("get with a bad agent", "METHOD=get&agentid=not-a-uuid&mutecrc=0");
        post("get with a braced agent", "METHOD=get&agentid={" + AgentA + "}&mutecrc=0");
        post("get with a bad crc", "METHOD=get&agentid=" + AgentA + "&mutecrc=abc");
        post("get with a negative crc", "METHOD=get&agentid=" + AgentA + "&mutecrc=-1");
        post("get with a crc past uint32", "METHOD=get&agentid=" + AgentA + "&mutecrc=4294967296");
        post("get with a spaced crc", "METHOD=get&agentid=" + AgentA + "&mutecrc=%200");
        post("no method", "agentid=" + AgentA + "&mutecrc=0");
        post("unknown method", "METHOD=nope&agentid=" + AgentA);
        post("update with no mute id", "METHOD=update&agentid=" + AgentA);
        post("update with a bad mute id", "METHOD=update&agentid=" + AgentA + "&muteid=zz");
        post("update with a bad type", "METHOD=update&agentid=" + AgentA + "&muteid=" + MuteA + "&mutetype=abc");
        // The same whitespace rule on `mutetype`: `Int32.TryParse` of the
        // pinned runtime refuses a non-breaking space, so this answers
        // Failure like "abc" does and stores nothing, while a port that
        // trims every whitespace character answers Success and stores the
        // row.
        post("update with a non-breaking-space type", "METHOD=update&agentid=" + AgentA + "&muteid=" + MuteA + "&mutetype=%C2%A01");
        post("update with a bad stamp", "METHOD=update&agentid=" + AgentA + "&muteid=" + MuteA + "&mutestamp=abc");
        post("update the first mute", "METHOD=update&agentid=" + AgentA + "&muteid=" + MuteA + "&mutename=Alpha&mutetype=1&muteflags=2&mutestamp=1700000000", table: true);
        string listed = post("get the list", "METHOD=get&agentid=" + AgentA + "&mutecrc=0");
        string crc = Crc(listed);
        post("get the list with its crc", "METHOD=get&agentid=" + AgentA + "&mutecrc=" + crc);
        post("get the list with a crc of one", "METHOD=get&agentid=" + AgentA + "&mutecrc=1");
        // `UInt32.TryParse` of the pinned runtime accepts a minus sign on
        // zero and trailing NULs after its whitespace: "-0" and "0%00"
        // parse to 0 and, the data crc being neither, answer the list like
        // the steps above, while "-1" above answers Failure. A port that
        // refuses every minus sign, or that strips more or fewer characters,
        // answers differently here.
        post("get the list with a minus-zero crc", "METHOD=get&agentid=" + AgentA + "&mutecrc=-0");
        post("get the list with a NUL-terminated zero crc", "METHOD=get&agentid=" + AgentA + "&mutecrc=0%00");
        // The agent written the ways a client may write it, now that a row exists
        // for the lookup to find.
        post("get the list with an uppercase agent", "METHOD=get&agentid=" + AgentA.ToUpperInvariant() + "&mutecrc=0");
        post("get the list with a spaced agent", "METHOD=get&agentid=%20" + AgentA + "&mutecrc=0");
        post("update the second mute", "METHOD=update&agentid=" + AgentA + "&muteid=" + MuteB + "&mutename=Beta&mutetype=2&muteflags=0&mutestamp=1700000001", table: true);
        post("get both mutes", "METHOD=get&agentid=" + AgentA + "&mutecrc=0");
        post("update without a stamp", "METHOD=update&agentid=" + AgentA + "&muteid=" + MuteA + "&mutename=Alpha", table: true, clock: true);
        post("get after the default stamp", "METHOD=get&agentid=" + AgentA + "&mutecrc=0");
        post("update a mute for another agent", "METHOD=update&agentid=" + AgentB + "&muteid=" + MuteA + "&mutename=Gamma&mutetype=1&muteflags=0&mutestamp=1700000002", table: true);
        post("get the other agent", "METHOD=get&agentid=" + AgentB + "&mutecrc=0");
        post("update with a pipe in the name", "METHOD=update&agentid=" + AgentC + "&muteid=" + MuteB + "&mutename=Delta|Echo&mutetype=1&muteflags=0&mutestamp=1700000003", table: true);
        post("update with a plus in the name", "METHOD=update&agentid=" + AgentC + "&muteid=" + MuteB + "&mutename=Fox+Two&mutetype=1&muteflags=0&mutestamp=1700000004", table: true);
        post("get the names with separators", "METHOD=get&agentid=" + AgentC + "&mutecrc=0");
        post("update with a 65 character name", "METHOD=update&agentid=" + AgentC + "&muteid=" + MuteA + "&mutename=" + new string('n', 65) + "&mutestamp=1700000005", table: true);
        post("update with no type or flags", "METHOD=update&agentid=" + AgentB + "&muteid=" + MuteB + "&mutename=Zeta&mutestamp=1700000006", table: true);
        post("update a mute for the fourth agent", "METHOD=update&agentid=" + AgentD + "&muteid=" + MuteA + "&mutename=Eta&mutetype=1&muteflags=0&mutestamp=1700000007", table: true);
        sql("seed a mute id that is not a uuid", $"update MuteList set {quote("MuteID")} = 'not-a-uuid' where {quote("AgentID")} = '{AgentD}' and {quote("MuteName")} = 'Eta'", table: true);
        post("get the mute id that is not a uuid", "METHOD=get&agentid=" + AgentD + "&mutecrc=0");
        post("delete a mute that is not there", "METHOD=delete&agentid=" + AgentA + "&muteid=" + MuteB + "&mutename=Nobody");
        post("delete with no name", "METHOD=delete&agentid=" + AgentA + "&muteid=" + MuteB);
        post("delete the second mute", "METHOD=delete&agentid=" + AgentA + "&muteid=" + MuteB + "&mutename=Beta", table: true);
        post("delete the first mute", "METHOD=delete&agentid=" + AgentA + "&muteid=" + MuteA + "&mutename=Alpha", table: true);
        post("get after the deletes", "METHOD=get&agentid=" + AgentA + "&mutecrc=0");
        post("delete with a bad agent", "METHOD=delete&agentid=not-a-uuid&muteid=" + MuteA);
        post("delete with a bad mute id", "METHOD=delete&agentid=" + AgentB + "&muteid=zz");
        post("delete the other agent's mute", "METHOD=delete&agentid=" + AgentB + "&muteid=" + MuteA + "&mutename=Gamma", table: true);
        post("delete the fourth agent's mute", "METHOD=delete&agentid=" + AgentD + "&muteid=" + MuteA + "&mutename=Eta", table: true);
        // A trailing NUL is the one thing outside the digits that
        // `Int32.TryParse` accepts, after its whitespace: "1\0" parses to 1
        // and this row is stored, where a port that refuses every NUL
        // answers Failure. The stamp is sent, so the run does not touch the
        // clock, and it is 1700000009 so that no snapshot can mistake it
        // for the recorded one. On SQLite the store keys on `AgentID` alone
        // (TB262), so this replaces the fourth agent's row; the other two
        // backends keep both.
        post("update with a NUL-terminated type", "METHOD=update&agentid=" + AgentD + "&muteid=" + MuteB + "&mutename=Theta&mutetype=1%00&muteflags=0&mutestamp=1700000009", table: true);
        post("shard refused", "METHOD=get&agentid=" + AgentA + "&mutecrc=0", true);
        post("empty body", "");
    }

    /// `Crc32.Compute` of the text a `get` returned, which is what the next
    /// request carries. The pin's own CRC, not a second implementation.
    static string Crc(string base64)
    {
        byte[] data = base64.Length == 0 ? Array.Empty<byte>() : Convert.FromBase64String(base64);
        return Crc32.Compute(data).ToString(CultureInfo.InvariantCulture);
    }

    /// The `result` of a reply, or "" when there is none.
    static string Result(string xml)
    {
        try
        {
            Dictionary<string, object> parsed = ServerUtils.ParseXmlResponse(xml);
            return parsed.TryGetValue("result", out object value) ? value?.ToString() ?? "" : "";
        }
        catch (Exception)
        {
            return "";
        }
    }

    static string Provider(string backend) => backend switch
    {
        "sqlite" => typeof(OpenSim.Data.SQLite.SQLiteFriendsData).Assembly.Location,
        "mysql" => typeof(OpenSim.Data.MySQL.MySqlFriendsData).Assembly.Location,
        _ => typeof(OpenSim.Data.PGSQL.PGSQLFriendsData).Assembly.Location,
    };

    /// The rows as they stand, read with plain SQL rather than through a plugin:
    /// each backend's own lookup differs, and the fixture has to show the rows.
    static JsonArray Snapshot(string backend, string ado, bool friends) =>
        Query(backend, ado, friends ? FriendsSelect(backend) : MuteSelect(backend));

    /// Every column is cast to text and aliased, so both sides read strings and
    /// the fixture's keys are the column names. A PostgreSQL `char(16)` keeps
    /// its padding through the cast, which is the point: `Convert.ToInt32`
    /// trims it and a port that does not trim reads a different number.
    static string FriendsSelect(string backend) => backend switch
    {
        "mysql" => "select cast(PrincipalID as char) as PrincipalID, cast(Friend as char) as Friend, cast(Flags as char) as Flags, cast(Offered as char) as Offered from Friends order by PrincipalID, Friend",
        "postgres" => "select \"PrincipalID\"::text as \"PrincipalID\", \"Friend\"::text as \"Friend\", \"Flags\"::text as \"Flags\", \"Offered\"::text as \"Offered\" from Friends order by \"PrincipalID\", \"Friend\"",
        _ => "select cast(PrincipalID as text) as PrincipalID, cast(Friend as text) as Friend, cast(Flags as text) as Flags, cast(Offered as text) as Offered from Friends order by PrincipalID, Friend",
    };

    static string MuteSelect(string backend) => backend switch
    {
        "mysql" => "select cast(AgentID as char) as AgentID, cast(MuteID as char) as MuteID, cast(MuteName as char) as MuteName, cast(MuteType as char) as MuteType, cast(MuteFlags as char) as MuteFlags, cast(Stamp as char) as Stamp from MuteList order by AgentID, MuteID, MuteName",
        "postgres" => "select \"AgentID\"::text as \"AgentID\", \"MuteID\"::text as \"MuteID\", \"MuteName\"::text as \"MuteName\", \"MuteType\"::text as \"MuteType\", \"MuteFlags\"::text as \"MuteFlags\", \"Stamp\"::text as \"Stamp\" from MuteList order by \"AgentID\", \"MuteID\", \"MuteName\"",
        _ => "select cast(AgentID as text) as AgentID, cast(MuteID as text) as MuteID, cast(MuteName as text) as MuteName, cast(MuteType as text) as MuteType, cast(MuteFlags as text) as MuteFlags, cast(Stamp as text) as Stamp from MuteList order by AgentID, MuteID, MuteName",
    };

    static JsonArray Query(string backend, string ado, string sql)
    {
        var rows = new JsonArray();
        foreach (JsonObject row in Read(backend, ado, sql))
            rows.Add(row);
        return rows;
    }

    /// The fixture with every reply's rows in one order, which is what `verify`
    /// compares. Neither table's queries has an `ORDER BY`, so the order of the
    /// rows in a reply is the engine's: rowid on SQLite, the primary key on MySQL,
    /// the heap on PostgreSQL, and where a row lands in the heap depends on the
    /// space the runs before it left. The recorded bytes stay what the pin
    /// answered; only this comparison lets that order differ. The Rust replays let
    /// it differ on PostgreSQL alone: they measure the SQLite and MySQL order as
    /// fixed by the seed steps, and compare those two byte for byte.
    static string Canonicalised(string json)
    {
        var root = JsonNode.Parse(json)!.AsObject();
        foreach (JsonNode node in root["steps"]!.AsArray())
        {
            if (node is not JsonObject step || step["reply"] is not JsonValue value)
                continue;
            if (!value.TryGetValue<string>(out string hex))
                continue;
            step["reply"] = JsonValue.Create(Convert.ToHexStringLower(SortRows(hex)));
        }
        return JsonSerializer.Serialize(root, new JsonSerializerOptions { WriteIndented = true });
    }

    /// One reply with its rows sorted and nothing else touched: the bodies of the
    /// `friend<i>` elements of a friends answer, or the lines of a mute list's
    /// base64 `result`. A reply that carries neither comes back as it went in.
    static byte[] SortRows(string hex)
    {
        string text = Encoding.UTF8.GetString(Convert.FromHexString(hex));
        int open = text.IndexOf("<result>", StringComparison.Ordinal);
        if (open >= 0)
        {
            int start = open + "<result>".Length;
            int end = text.IndexOf("</result>", start, StringComparison.Ordinal);
            if (end > start)
            {
                string decoded;
                try
                {
                    decoded = Encoding.UTF8.GetString(Convert.FromBase64String(text[start..end]));
                }
                catch (FormatException)
                {
                    return Convert.FromHexString(hex);
                }
                if (decoded.Contains('\uFFFD'))
                {
                    // Not text: the replacement character would collapse two
                    // different payloads into one, so this reply compares raw.
                    return Convert.FromHexString(hex);
                }
                string[] lines = decoded.Split('\n');
                Array.Sort(lines, StringComparer.Ordinal);
                string sorted = text[..start]
                    + Convert.ToBase64String(Encoding.UTF8.GetBytes(string.Join("\n", lines)))
                    + text[end..];
                return Encoding.UTF8.GetBytes(sorted);
            }
        }
        var skeleton = new StringBuilder();
        var bodies = new List<string>();
        string rest = text;
        while (true)
        {
            int begin = rest.IndexOf("<friend", StringComparison.Ordinal);
            if (begin < 0)
                break;
            int tag = rest.IndexOf('>', begin);
            if (tag < 0)
                break;
            string name = rest.Substring(begin + 1, tag - begin - 1).Split(' ')[0];
            string closing = "</" + name + ">";
            int finish = rest.IndexOf(closing, tag + 1, StringComparison.Ordinal);
            if (finish < 0)
                break;
            skeleton.Append(rest, 0, begin);
            skeleton.Append("<friend/>");
            bodies.Add(rest.Substring(tag + 1, finish - tag - 1));
            rest = rest.Substring(finish + closing.Length);
        }
        if (bodies.Count == 0)
            return Convert.FromHexString(hex);
        skeleton.Append(rest);
        bodies.Sort(StringComparer.Ordinal);
        return Encoding.UTF8.GetBytes(skeleton.ToString() + "\n" + string.Join("\n", bodies) + "\n");
    }

    /// Replace one measured stamp everywhere a snapshot carries it. Only the
    /// `Stamp` cell is replaced: the reply of the step that chose it holds no
    /// stamp, and every other number in a snapshot is one a step sent itself.
    static void NormaliseStamp(JsonNode node, string recorded)
    {
        switch (node)
        {
            case JsonArray array:
                foreach (JsonNode child in array)
                    NormaliseStamp(child, recorded);
                break;
            case JsonObject map:
                if (map["Stamp"] is JsonValue value
                    && value.TryGetValue<string>(out string text)
                    && text == recorded)
                {
                    map["Stamp"] = JsonValue.Create(DefaultStamp.ToString(CultureInfo.InvariantCulture));
                }
                foreach (KeyValuePair<string, JsonNode> pair in map)
                    NormaliseStamp(pair.Value, recorded);
                break;
        }
    }

    /// The `Stamp` one recorded row carries, or "" when the row is not there.
    static string Stamp(JsonNode table, string agent, string mute, string name)
    {
        if (table is not JsonArray rows)
            return "";
        foreach (JsonNode row in rows)
        {
            if (row is not JsonObject cells)
                continue;
            if (Cell(cells, "AgentID") != agent || Cell(cells, "MuteID") != mute || Cell(cells, "MuteName") != name)
                continue;
            return Cell(cells, "Stamp");
        }
        return "";
    }

    static string Cell(JsonObject cells, string key) =>
        cells[key] is JsonValue value && value.TryGetValue<string>(out string text) ? text : "";

    /// Every row as text. A PostgreSQL `char(16)` arrives padded and the
    /// fixture keeps that padding, because `Convert.ToInt32` trims it and a
    /// port that does not trim reads a different number.
    static List<JsonObject> Read(string backend, string ado, string sql)
    {
        var rows = new List<JsonObject>();
        if (backend == "mysql")
        {
            using var db = new MySqlConnection(ado);
            db.Open();
            using var cmd = new MySqlCommand(sql, db);
            using var reader = cmd.ExecuteReader();
            while (reader.Read())
                rows.Add(Text(reader));
            return rows;
        }
        if (backend == "postgres")
        {
            using var db = new NpgsqlConnection(ado);
            db.Open();
            using var cmd = new NpgsqlCommand(sql, db);
            using var reader = cmd.ExecuteReader();
            while (reader.Read())
                rows.Add(Text(reader));
            return rows;
        }
        using var lite = new SQLiteConnection(ado);
        lite.Open();
        using var scmd = new SQLiteCommand(sql, lite);
        using var sreader = scmd.ExecuteReader();
        while (sreader.Read())
            rows.Add(Text(sreader));
        return rows;
    }

    static JsonObject Text(IDataReader reader)
    {
        var row = new JsonObject();
        for (int index = 0; index < reader.FieldCount; index++)
            row[reader.GetName(index)] = reader.IsDBNull(index)
                ? ""
                : Convert.ToString(reader.GetValue(index), CultureInfo.InvariantCulture) ?? "";
        return row;
    }

    static void Execute(string backend, string ado, string sql)
    {
        if (backend == "mysql")
        {
            using var db = new MySqlConnection(ado);
            db.Open();
            using var cmd = new MySqlCommand(sql, db);
            cmd.ExecuteNonQuery();
            return;
        }
        if (backend == "postgres")
        {
            using var db = new NpgsqlConnection(ado);
            db.Open();
            using var cmd = new NpgsqlCommand(sql, db);
            cmd.ExecuteNonQuery();
            return;
        }
        using var lite = new SQLiteConnection(ado);
        lite.Open();
        using var scmd = new SQLiteCommand(sql, lite);
        scmd.ExecuteNonQuery();
    }

    /// The ids this fixture owns. A shared MySQL or PostgreSQL database keeps
    /// other stores' rows, so only these are removed. Each removal is a recorded
    /// step, because a replay has to clear the same ids.
    static void Clean(string backend, string ado, bool friends, List<JsonObject> steps)
    {
        string table = friends ? "Friends" : "MuteList";
        string column = friends ? "PrincipalID" : "AgentID";
        string quoted = backend == "postgres" ? "\"" + column + "\"" : "`" + column + "`";
        // The junk principal is a friends id: the mute-list suite keys its rows
        // on AgentID, never stores one, and its committed fixture clears the
        // seven ids this suite owns.
        string[] ids = friends
            ? new[] { AgentA, AgentB, AgentC, AgentD, Hypergrid, Percent, Underscore, Junk }
            : new[] { AgentA, AgentB, AgentC, AgentD, Hypergrid, Percent, Underscore };
        foreach (string id in ids)
        {
            string statement = $"delete from {table} where {quoted} = '{Escape(id)}'";
            Execute(backend, ado, statement);
            steps.Add(new JsonObject
            {
                ["label"] = "clear " + id,
                ["kind"] = "sql",
                ["sql"] = statement,
            });
        }
    }

    /// The ids are constants of this file and carry no quote; this keeps one
    /// stray apostrophe from becoming a syntax error instead of a failure.
    static string Escape(string value) => value.Replace("'", "''");

    /// The committed schema fixture when the task set `FERROAN_FRIENDS_SQLITE_DIR`,
    /// so both sides start from the same file; an empty file otherwise, which the
    /// pin's own migration fills.
    static string Prepare(string name, List<string> temporary)
    {
        string directory = Environment.GetEnvironmentVariable("FERROAN_FRIENDS_SQLITE_DIR") ?? "";
        string file = Path.Combine(
            Path.GetTempPath(),
            "ferroan-" + Path.GetFileNameWithoutExtension(name) + "-" + Guid.NewGuid().ToString("N") + ".db");
        string committed = directory.Length == 0 ? "" : Path.Combine(directory, name);
        if (committed.Length != 0 && File.Exists(committed))
        {
            File.Copy(committed, file);
            Console.WriteLine("sqlite: started from the committed " + name);
        }
        else
        {
            File.WriteAllBytes(file, Array.Empty<byte>());
            Console.WriteLine("sqlite: started from an empty file; the pin's migration builds the schema");
        }
        temporary.Add(file);
        return file;
    }

    static void TryDelete(string file)
    {
        try { File.Delete(file); } catch (IOException) { }
    }
}