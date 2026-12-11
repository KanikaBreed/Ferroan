// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// The grid service suite: the pinned `GridService` and
// `GridServerPostHandler` on a loopback BaseHttpServer over the Null provider
// or MySQL. Every observation is what the pin answers, including where the two
// providers disagree — a hand-built row the Null provider keeps and MySQL
// refuses, and the read-back each provider's cells then answer — so a port
// that answers one provider's shape fails here.
//
// The five methods this build serves are the only ones recorded; the name
// lookups and the region lists are a later part of P1.6 and belong to their
// own recording. The clock never reaches a reply: `last_seen` is a stored cell
// the wire does not show, so no step needs the friends suite's stamp
// normalisation.

#nullable enable

using System.Globalization;
using System.Net;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using MySqlConnector;
using Nini.Config;
using OpenMetaverse;
using OpenSim.Data;
using OpenSim.Framework.Servers.HttpServer;
using OpenSim.Framework.ServiceAuth;
using OpenSim.Server.Handlers.Grid;
using OpenSim.Services.Interfaces;

/// One POST per step, and the reply the pin gave.
delegate void PostStep(string label, string body, bool shard = false);

/// One row the fixture seeds through the store the service holds. The register
/// flow cannot write these rows: a flags cell that is missing or not an
/// integer, a row without an endpoint, a hyperlink.
delegate void SeedStep(string label, RegionData row);

/// One statement the MySQL fixture seeds behind the store, so a replay clears
/// and shapes the same table.
delegate void SqlStep(string label, string statement);

static class ServiceMode
{
    /// The realm the MySQL fixture uses. The pin's migration names `regions`,
    /// so the fixture's table follows it once and the run then touches only
    /// its own, leaving the shared `regions` table of the cross-read alone.
    const string Realm = "grid_service";

    /// The nil UUID, and it has to be the real one: `GridService.cs` 283
    /// compares a reservation's `PrincipalID` cell against `UUID.ZeroString`,
    /// and `MySQLRegionData` appends `and ScopeID = ?scopeID` only for a
    /// non-zero scope (63–81 for the name search, 147–164 for the id read,
    /// 166–215 for the overlap box), while `NullRegionData`'s overlap box
    /// (196–214) takes a scope and never filters on it, the file's only other
    /// mention of `ScopeID` being the commented-out debug log at 222. Every
    /// seed row is stored under `UUID.Zero` (the `Row` helper's `ScopeID`), so
    /// a registration carrying any other scope sees none of them on MySQL and
    /// sees all of them on Null. A placeholder here would silently drop the
    /// reservation, authenticate, NoMove and LockedOut branches from the MySQL
    /// recording, and leave the two providers agreeing for the wrong reason.
    const string Nil = "00000000-0000-0000-0000-000000000000";
    const string Scope = "dddddddd-dddd-4000-8000-0000000000f1";
    const string OtherScope = "dddddddd-dddd-4000-8000-0000000000f2";

    /// The estate owner every registration and seed row carries. One constant
    /// because the tailed-owner step splices a tail onto this text: a second
    /// copy of the literal in the step would drift from `Register` and the
    /// splice would match nothing.
    const string Owner = "00000000-0000-4000-8000-0000000000ff";

    static UUID Id(int suffix) => UUID.Parse($"dddddddd-dddd-4000-8000-{suffix:x12}");

    public static int Run(string mode, string action, string pin, uint port, string path)
    {
        // The pin's `ServiceBase.LoadPlugin` resolves the `StorageProvider`
        // with `Assembly.LoadFrom`, which reads a bare name against the
        // current directory; a real server runs from its own bin directory,
        // so this one does too. The fixture path the caller passes is absolute.
        Directory.SetCurrentDirectory(AppContext.BaseDirectory);
        // The providers lower-case names and format integers through the
        // process culture.
        CultureInfo.CurrentCulture = CultureInfo.InvariantCulture;
        bool mysql = mode == "service-mysql";
        string ado = "";

        var config = new IniConfigSource();
        IConfig section = config.AddConfig("GridService");
        section.Set("LocalServiceModule", "OpenSim.Services.GridService.dll:GridService");
        section.Set("StorageProvider", mysql ? "OpenSim.Data.MySQL.dll" : "OpenSim.Data.Null.dll");
        if (mysql)
        {
            ado = Environment.GetEnvironmentVariable("FERROAN_REGIONS_ADO_MYSQL") ?? "";
            if (ado.Length == 0)
                throw new InvalidOperationException("missing ADO connection for MySQL (FERROAN_REGIONS_ADO_MYSQL)");
            section.Set("ConnectionString", ado);
            section.Set("Realm", Realm);
        }
        else
        {
            // "!static" keeps this process's own map, so the recording does not
            // depend on what an earlier run in the same process stored.
            section.Set("ConnectionString", "!static");
            // The Null realm needs no isolation of its own, unlike the MySQL
            // run's `grid_service` table above. `NullRegionData` keeps its rows
            // in the instance's own `Dictionary<UUID, RegionData>` and its
            // constructor never reads the realm it is handed — the only other
            // mention of `realm` in the file is the commented-out log at 52 —
            // so naming it `regions`, the value `GridServiceBase.cs` 43 already
            // defaults to, writes no table anywhere. Nothing else can observe
            // it either: `"!static"` sets `m_useStaticInstance = false`
            // (NullRegionData.cs 59–60), so this instance never delegates to
            // the static `Instance`, and the MySQL cross-read is a different
            // provider over a different invocation (Program.cs 12–30 dispatches
            // one mode per run). The Rust replay builds its own map the same
            // way (`NullRegionData::local()`, tests/grid_service.rs 87).
            section.Set("Realm", "regions");
        }
        // The flag composition runs on every registration: a default line,
        // one by region name, and — when the name has no line of its own —
        // one by region id (GridService.cs 375–376). A bad spec would throw
        // inside the pin's `ParseFlags` catch with a null `MainConsole`, an
        // artifact of the oracle rather than of the service, so every line is
        // well formed.
        section.Set("DefaultRegionFlags", "DefaultRegion");
        section.Set("Region_Ferroan", "FallbackRegion");
        // The by-id line the "Id Spec" registration below composes from: that
        // name has no line, so the pin falls through to this one.
        section.Set("Region_" + Id(31).ToString(), "FallbackRegion");

        var service = new ProbeService(config);
        var server = new BaseHttpServer(port) { ListenIPAddress = IPAddress.Loopback };
        server.AddStreamHandler(new GridServerPostHandler(service, ServiceAuth.Create(config, "GridService")));

        var steps = new List<JsonObject>();
        using var client = new HttpClient(new SocketsHttpHandler { UseProxy = false }) { Timeout = TimeSpan.FromSeconds(10) };

        void Post(string label, string body, bool shard = false)
        {
            using var request = new HttpRequestMessage(HttpMethod.Post, "http://127.0.0.1:" + port + "/grid");
            request.Content = new StringContent(body, Encoding.UTF8, "application/x-www-form-urlencoded");
            if (shard)
                request.Headers.TryAddWithoutValidation("X-SecondLife-Shard", "fixture");
            using var response = client.Send(request);
            byte[] reply = response.Content.ReadAsByteArrayAsync().GetAwaiter().GetResult();
            steps.Add(new JsonObject
            {
                ["label"] = label,
                ["kind"] = "post",
                ["route"] = "/grid",
                ["body"] = body,
                ["shard"] = shard,
                ["status"] = (int)response.StatusCode,
                ["contentType"] = response.Content.Headers.ContentType?.ToString() ?? "",
                ["reply"] = Convert.ToHexStringLower(reply),
            });
        }

        void Seed(string label, RegionData row)
        {
            // Every cell the suite writes is a string; the replay reads them
            // back as strings, so a cell that is not one would fail there.
            var data = new JsonObject();
            foreach (var (key, value) in row.Data)
                data[key] = JsonValue.Create(value);
            var step = new JsonObject
            {
                ["label"] = label,
                ["kind"] = "seed",
                ["id"] = row.RegionID.ToString(),
                ["scope"] = row.ScopeID.ToString(),
                ["name"] = row.RegionName,
                ["x"] = row.posX,
                ["y"] = row.posY,
                ["sizeX"] = row.sizeX,
                ["sizeY"] = row.sizeY,
                ["data"] = data,
            };
            try
            {
                step["result"] = service.Regions.Store(row);
            }
            catch (Exception e)
            {
                step["result"] = e.GetType().Name;
            }
            steps.Add(step);
        }

        void Sql(string label, string statement)
        {
            steps.Add(new JsonObject { ["label"] = label, ["kind"] = "sql", ["sql"] = statement });
        }

        if (mysql)
        {
            // The service constructor above ran the pin's `GridStore`
            // migration, which created and upgraded `regions`; the fixture's
            // table follows it once and is empty before the steps seed it.
            // The pin's `Store` swallows a failed statement and answers false,
            // so a seed against a table that does not exist would record false
            // for every row. A replay runs the same two statements, so it
            // starts from the same empty table.
            var create = "CREATE TABLE IF NOT EXISTS `" + Realm + "` LIKE `regions`";
            var clear = "DELETE FROM `" + Realm + "`";
            using (var connection = new MySqlConnection(ado))
            {
                connection.Open();
                foreach (var statement in new[] { create, clear })
                {
                    using var command = new MySqlCommand(statement, connection);
                    command.ExecuteNonQuery();
                }
            }
            Sql("create the realm table", create);
            Sql("clear the realm table", clear);
        }

        server.Start(false, false);
        try
        {
            Steps(Post, Seed, service);
        }
        finally
        {
            server.Stop();
        }

        // The realm and the behavior keys the Rust replay reads back, so the
        // replay builds the same settings the pin ran with and a change to the
        // ini here fails the replay instead of drifting beside it. The flag
        // lines travel as one dictionary: the replay collects every top-level
        // `Region_` key, and a by-id line's key is not a C# identifier.
        var configLines = new Dictionary<string, string>
        {
            ["DeleteOnUnregister"] = section.Get("DeleteOnUnregister", "true"),
            ["AllowDuplicateNames"] = section.Get("AllowDuplicateNames", "false"),
            ["DefaultRegionFlags"] = section.Get("DefaultRegionFlags", ""),
            ["Region_Ferroan"] = section.Get("Region_Ferroan", ""),
            ["Region_" + Id(31).ToString()] = section.Get("Region_" + Id(31).ToString(), ""),
        };
        var json = JsonSerializer.Serialize(
            new
            {
                pin,
                backend = mysql ? "mysql" : "null",
                suite = "grid",
                realm = mysql ? Realm : "regions",
                config = configLines,
                steps,
            },
            new JsonSerializerOptions { WriteIndented = true, NewLine = "\n" }) + "\n";
        if (action == "generate")
        {
            Directory.CreateDirectory(Path.GetDirectoryName(path)!);
            File.WriteAllText(path, json);
        }
        else if (File.ReadAllText(path) != json)
        {
            Console.Error.WriteLine("grid service observations differ");
            return 1;
        }
        Console.WriteLine("grid service: " + steps.Count + " steps recorded on " + (mysql ? "MySQL" : "Null"));
        return 0;
    }

    static void Steps(PostStep post, SeedStep seed, ProbeService service)
    {
        var ferroan = Id(1);
        var east = Id(2);
        var north = Id(3);
        var plain = Id(8);
        var probe = Id(19);

        // The rows the register flow cannot write. On Null every seed is kept;
        // on MySQL the two malformed flags rows are refused by the int column
        // and the row without an endpoint keeps a NULL cell, so the steps below
        // record each provider's own answer.
        seed("seed the reserved row", Row(Id(11), "Reserved Zone", 4352, 4608, "128",
            ("PrincipalID", Nil)));
        seed("seed the auth reservation", Row(Id(12), "Auth Hold", 4352, 4864, "128",
            ("PrincipalID", "6ba7b810-9dad-11d1-80b4-00c04fd430c8")));
        seed("seed the authenticate row", Row(Id(13), "Authenticate", 4352, 5120, "256"));
        seed("seed the persistent row", Row(Id(14), "Persistent Keep", 4352, 5376, "20"));
        seed("seed the row without a flags cell", Row(Id(15), "No Flags Cell", 16640, 16384, null));
        seed("seed the row with bad flags", Row(Id(16), "Bad Flags", 16384, 16640, "abc"));
        seed("seed the hyperlink", Row(Id(17), "West Link", 7936, 7936, "512"));
        seed("seed the NoMove row", Row(Id(21), "No Move", 36864, 8192, "64"));
        seed("seed the LockedOut row", Row(Id(22), "Locked Out", 36864, 8448, "32"));
        seed("seed the row without a server port", Row(Id(23), "No Endpoint", 40960, 12288, "4",
            ("serverPort", null)));

        // The lookups first, while the table holds only the seeds.
        post("neighbours of nobody", "METHOD=get_neighbours&REGIONID=" + Id(240));
        post("no method", "uuid=" + ferroan);
        post("unknown method", "METHOD=nope&REGIONID=" + ferroan);
        post("a list where the method belongs", "METHOD[]=" + "register");

        // The registrations, in the order the fixtures read them back.
        post("register Ferroan", Register(ferroan, "Ferroan", 8192, 8192));
        post("read back Ferroan", "METHOD=get_region_by_uuid&REGIONID=" + ferroan);
        post("register Ferroan East", Register(east, "Ferroan East", 8448, 8192));
        post("register Ferroan North", Register(north, "Ferroan North", 8192, 8448));
        post("read back Ferroan East", "METHOD=get_region_by_uuid&REGIONID=" + east);
        post("read a braced region id", "METHOD=get_region_by_uuid&REGIONID={" + ferroan + "}");
        post("read an uppercase region id", "METHOD=get_region_by_uuid&REGIONID=" + east.ToString().ToUpperInvariant());
        post("register Plain Zone", Register(plain, "Plain Zone", 12288, 12288));
        post("position lookup inside Plain Zone", "METHOD=get_region_by_position&X=12300&Y=12300");
        post("position lookup on the corner", "METHOD=get_region_by_position&X=12288&Y=12288");
        post("position lookup outside", "METHOD=get_region_by_position&X=12032&Y=12032");
        post("position lookup with junk", "METHOD=get_region_by_position&X=abc&Y=99999");
        post("register Probe", Register(probe, "Probe", 16384, 16384));

        // The neighbours of the probe: on Null the malformed rows sit in the
        // box and the pin's `Convert.ToInt32` throws for the whole answer; on
        // MySQL neither row exists and the box answers null.
        post("neighbours of Probe", "METHOD=get_neighbours&REGIONID=" + probe);
        post("neighbours of Ferroan", "METHOD=get_neighbours&REGIONID=" + ferroan);

        // The version check: the ranges overlap only at 1.
        post("register with no versions", Register(Id(4), "No Versions", 20480, 8192, versions: ""));
        post("register versions 0 to 2", Register(Id(4), "No Versions", 20480, 8192, versions: "VERSIONMIN=0&VERSIONMAX=2"));
        post("register versions -1 to 9", Register(Id(5), "Wide Versions", 20480, 8448, versions: "VERSIONMIN=-1&VERSIONMAX=9"));
        post("register versions 2 to 2", Register(Id(6), "Future Versions", 20480, 8704, versions: "VERSIONMIN=2&VERSIONMAX=2"));
        post("register versions 0 to 0", Register(Id(7), "Old Versions", 20480, 8960, versions: "VERSIONMIN=0&VERSIONMAX=0"));
        post("register versions 1 to 0", Register(Id(9), "Reversed Versions", 20480, 9216, versions: "VERSIONMIN=1&VERSIONMAX=0"));
        post("register versions x to x", Register(Id(10), "Junk Versions", 20480, 9472, versions: "VERSIONMIN=x&VERSIONMAX=x"));

        // The refusals, in the pin's order.
        post("register the zero uuid", Register(UUID.Zero, "Zero", 24576, 8192));
        post("register at the reserved Y", Register(Id(241), "Reserved Y", 24576, 4096));
        post("register over an existing region", Register(Id(242), "Overlap", 8192, 8192));
        post("register a duplicate name", Register(Id(243), "Ferroan", 45056, 8192));
        post("register a NoMove row elsewhere", Register(Id(21), "No Move", 37120, 8192));
        post("register a LockedOut row elsewhere", Register(Id(22), "Locked Out", 37120, 8448));
        post("register the reserved row's own id", Register(Id(11), "Reserved Zone", 4352, 4608));
        post("register the auth reservation's own id", Register(Id(12), "Auth Hold", 4352, 4864));
        post("register the authenticate row's own id", Register(Id(13), "Authenticate", 4352, 5120));

        // The constructor's refusals answer the communication failure; the
        // endpoint's null answers the bare document past it.
        var braced = Id(140);
        post("register a braced uuid", Splice(Register(braced, "Braced", 28672, 8192), "uuid=" + braced, "uuid={" + braced + "}"));
        post("register a comma locX", Splice(Register(Id(141), "Comma", 28672, 8192), "locX=28672", "locX=1,024"));
        post("register an overflowing locX", Splice(Register(Id(142), "Overflow", 28672, 8192), "locX=28672", "locX=9999999999"));
        post("register an out-of-range access", Splice(Register(Id(143), "Access", 28672, 8192), "access=13", "access=256"));
        post("register without a uuid key", Splice(Register(Id(144), "No Id", 28672, 8192), "uuid=" + Id(144) + "&", ""));
        post("register without a server port", Splice(Register(Id(244), "No Port", 45056, 8448), "&serverPort=8002", ""));

        // The constructor's tail, the other half of the rule above. `new UUID`
        // (IGridService.cs 329, 397) reads nothing past the 36- or 32-character
        // body, so a tab after a valid uuid constructs it and the stored row
        // carries the body alone; `UUID.TryParse`, which the two texture keys
        // use (387–391) and which a wrong port would use here, answers false for
        // the same text and the registration would then answer the communication
        // failure. The read-backs are what pin the tail as dropped rather than
        // stored. Neither position nor name reaches a later step's overlap box,
        // name search or move read.
        var tailed = Id(150);
        post("register a tailed uuid",
            Splice(Register(tailed, "Tail Id", 28672, 8704), "uuid=" + tailed,
                "uuid=" + tailed + "%09"));
        post("read back the tailed uuid", "METHOD=get_region_by_uuid&REGIONID=" + tailed);
        post("register a tailed owner uuid",
            Splice(Register(Id(151), "Tail Owner", 28672, 8960), "owner_uuid=" + Owner,
                "owner_uuid=" + Owner + "%09"));
        post("read back the tailed owner uuid", "METHOD=get_region_by_uuid&REGIONID=" + Id(151));

        // The `sizeY` else-branch (TB303): the request's sizeX is dropped and
        // sizeY stays zero.
        post("register without a sizeY", Splice(Splice(Register(Id(49), "No Size Y", 40960, 8192), "&sizeY=256", ""), "sizeX=256", "sizeX=512"));
        post("read back the TB303 region", "METHOD=get_region_by_uuid&REGIONID=" + Id(49));

        // A Token with no value reads as the empty string, as the pin's
        // parser writes it.
        post("register with an empty Token", Register(Id(50), "Empty Token", 40960, 8448, token: "Token"));
        post("read back the empty Token", "METHOD=get_region_by_uuid&REGIONID=" + Id(50));

        // The by-id flag line (GridService.cs 375–376): "Id Spec" has no
        // `Region_<name>` line, so the composition falls through to the
        // `Region_<id>` line the ini sets and composes 1 | 2 | 4 = 7. No step
        // after this one reads the position or enumerates the table, so the
        // row cannot perturb them.
        post("register the by-id spec", Register(Id(31), "Id Spec", 28672, 12288));
        post("read back the by-id spec", "METHOD=get_region_by_uuid&REGIONID=" + Id(31));

        // The move: the same id elsewhere deletes the old row and stores the
        // new one with the composed flags.
        post("move Ferroan elsewhere", Register(ferroan, "Ferroan", 32768, 8192));
        post("read back the moved region", "METHOD=get_region_by_uuid&REGIONID=" + ferroan);
        post("position lookup after the move", "METHOD=get_region_by_position&X=32800&Y=8300");

        // A scope the zero scope reads and another scope does not.
        post("register under a scope", Register(Id(65), "Scoped", 45056, 8704, scope: Scope));
        post("read the scoped region under the zero scope", "METHOD=get_region_by_uuid&REGIONID=" + Id(65));
        post("read the scoped region under another scope", "METHOD=get_region_by_uuid&REGIONID=" + Id(65) + "&SCOPEID=" + OtherScope);
        post("deregister the scoped region", "METHOD=deregister&REGIONID=" + Id(65));
        post("read back the deregistered region", "METHOD=get_region_by_uuid&REGIONID=" + Id(65));

        // The same position as a seed row, taken under a scope the seed row is
        // not stored in. `NullRegionData`'s overlap search never reads the scope
        // (196–214) and so refuses the take; `MySQLRegionData` appends
        // `and ScopeID = ?scopeID` for a non-zero scope (166–215), sees no row,
        // and registers. The two answers are each provider's own and the
        // recording keeps both, which is what makes the scope clause observable
        // on MySQL instead of assumed from it: with every registration carrying
        // the zero scope, as the fixtures above do, a store that dropped the
        // clause would record the same answers. The row this writes on MySQL is
        // read under both scopes and reaches no later step's box, name search or
        // move read.
        post("register over a zero-scope row under a scope", Register(Id(66), "Scoped Take", 4352, 5376, scope: Scope));
        post("read the scoped take under the zero scope", "METHOD=get_region_by_uuid&REGIONID=" + Id(66));
        post("read the scoped take under another scope", "METHOD=get_region_by_uuid&REGIONID=" + Id(66) + "&SCOPEID=" + OtherScope);

        // The deregistrations.
        post("deregister nobody", "METHOD=deregister&REGIONID=" + Id(240));
        post("deregister with no region id", "METHOD=deregister");
        post("deregister the row without a flags cell", "METHOD=deregister&REGIONID=" + Id(15));
        post("deregister the persistent row", "METHOD=deregister&REGIONID=" + Id(14));
        post("read back the persistent row", "METHOD=get_region_by_uuid&REGIONID=" + Id(14));
        post("deregister Ferroan North", "METHOD=deregister&REGIONID=" + north);
        post("read back Ferroan North", "METHOD=get_region_by_uuid&REGIONID=" + north);

        // The rows whose read-back differs by provider: the one without a
        // flags cell throws on Null where MySQL refused the row, and the one
        // without an endpoint keeps a null cell MySQL's reader carries as null
        // — a stored NULL reads as zero there, where Null's missing key leaves
        // the endpoint null and the document throws.
        post("read the row without a flags cell", "METHOD=get_region_by_uuid&REGIONID=" + Id(15));
        post("read the row with bad flags", "METHOD=get_region_by_uuid&REGIONID=" + Id(16));
        post("read the row without a server port", "METHOD=get_region_by_uuid&REGIONID=" + Id(23));

        // The shard header the pin's `ServiceAuth.Create` refuses.
        post("shard refused", Register(east, "Ferroan East", 8448, 8192), shard: true);

        // An empty body.
        post("empty body", "");
    }

    /// Splice one spelling into a registration body, and refuse the splice when
    /// the text is not there. A `Replace` that matches nothing records a step
    /// that proves nothing — the pin answers the plain registration and the
    /// replay posts the same plain body — so the run fails here instead of
    /// writing a fixture whose new case is a duplicate of an old one. Every
    /// step in `Steps` that alters a body comes through here, the `sizeY` step
    /// through two nested calls, so no step can quietly post the body above it.
    static string Splice(string body, string from, string to)
    {
        if (!body.Contains(from))
            throw new InvalidOperationException("the registration body carries no " + from);
        return body.Replace(from, to);
    }

    /// One registration form: the fields a viewer's handshake carries, minus
    /// whatever the step drops. The field order carries no meaning; the pin's
    /// parser keys every field.
    static string Register(UUID id, string name, int x, int y, string versions = "VERSIONMIN=1&VERSIONMAX=1",
        string scope = Nil, string token = "Token=register-token")
        => "SCOPEID=" + scope + (versions.Length == 0 ? "" : "&" + versions) + "&METHOD=register&uuid=" + id +
           "&locX=" + x + "&locY=" + y + "&sizeX=256&sizeY=256&regionName=" + Uri.EscapeDataString(name) +
           "&serverIP=192.0.2.10&serverHttpPort=9000&serverURI=" + Uri.EscapeDataString("http://192.0.2.10:9000/") +
           "&serverPort=8002&regionMapTexture=" + Nil + "&parcelMapTexture=" + Nil +
           "&access=13&regionSecret=register-secret&owner_uuid=" + Owner + "&" + token;

    static RegionData Row(UUID id, string name, int x, int y, string? flags,
        params (string, string?)[] extra)
    {
        var data = new Dictionary<string, object>
        {
            ["uuid"] = id.ToString(),
            ["locX"] = x.ToString(),
            ["locY"] = y.ToString(),
            ["sizeX"] = "256",
            ["sizeY"] = "256",
            ["regionName"] = name,
            ["serverIP"] = "10.1.0.1",
            ["serverHttpPort"] = "9000",
            ["serverURI"] = "http://10.1.0.1:9000/",
            ["serverPort"] = "8002",
            ["regionMapTexture"] = Nil,
            ["parcelMapTexture"] = Nil,
            ["access"] = "13",
            ["regionSecret"] = "seed-secret",
            ["owner_uuid"] = Owner,
            ["Token"] = "token-" + name.Replace(' ', '-'),
            ["regionHandle"] = (((ulong)(uint)x) << 32 | (uint)y).ToString(),
            ["last_seen"] = "1700000000",
        };
        if (flags != null)
            data["flags"] = flags;
        foreach (var (key, value) in extra)
        {
            if (value == null)
                data.Remove(key);
            else
                data[key] = value;
        }
        return new RegionData
        {
            RegionID = id,
            ScopeID = UUID.Zero,
            RegionName = name,
            posX = x,
            posY = y,
            sizeX = 256,
            sizeY = 256,
            Data = data,
        };
    }

    /// The service with its store exposed, so the fixture can seed the rows
    /// the register flow cannot write.
    sealed class ProbeService : OpenSim.Services.GridService.GridService
    {
        public ProbeService(IConfigSource config)
            : base(config) { }

        public IRegionData Regions => m_Database;
    }
}
