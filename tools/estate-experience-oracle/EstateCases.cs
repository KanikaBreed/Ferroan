// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Net;
using MySqlConnector;
using Nini.Config;
using Npgsql;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Framework.Servers.HttpServer;
using OpenSim.Framework.ServiceAuth;
using OpenSim.Server.Base;
using OpenSim.Server.Handlers;
using OpenSim.Services.EstateService;

// GET and POST /estates against EstateDataService on one backend. SQLite is a
// copy of fixtures/db/sqlite/EstateStore.db. MySQL and PostgreSQL are emptied
// and their estate id counters reset before the run.
static class EstateCases
{
    const string R1 = "11111111-1111-4111-8111-111111111111";
    const string R2 = "22222222-2222-4222-8222-222222222222";
    const string R3 = "33333333-3333-4333-8333-333333333333";
    const string Owner = "44444444-4444-4444-8444-444444444444";
    const string Manager = "55555555-5555-4555-8555-555555555555";
    const string User = "66666666-6666-4666-8666-666666666666";
    const string Group = "77777777-7777-4777-8777-777777777777";
    const string Allowed = "88888888-8888-4888-8888-888888888888";
    const string Key = "99999999-9999-4999-8999-999999999999";
    const string Blocked = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    const string Banned = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
    const string Banner = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";

    public static readonly string[] Tables =
    {
        "estate_settings", "estate_map", "estateban", "estate_managers", "estate_users", "estate_groups",
        "estate_allowed_experiences", "estate_key_experiences", "estate_blocked_experiences",
    };

    public static int Run(string action, string pin, uint port, string path, string mode)
    {
        string backend = mode == "estate-mysql" ? "mysql" : mode == "estate-postgres" ? "postgres" : "sqlite";
        string file = null;
        string ado;
        if (backend == "sqlite")
        {
            string seed = Environment.GetEnvironmentVariable("FERROAN_ESTATE_SEED");
            if (string.IsNullOrEmpty(seed))
                seed = Path.Combine(Path.GetDirectoryName(Path.GetFullPath(path))!, "..", "db", "sqlite", "EstateStore.db");
            file = Path.GetTempFileName();
            File.Copy(seed, file, true);
            ado = "Data Source=" + file + ";Version=3;Pooling=False;";
        }
        else
        {
            ado = Environment.GetEnvironmentVariable(backend == "mysql" ? "FERROAN_ESTATE_ADO_MYSQL" : "FERROAN_ESTATE_ADO_POSTGRES") ?? "";
            if (ado.Length == 0)
                throw new InvalidOperationException("missing ADO connection for " + backend);
        }

        var config = new IniConfigSource();
        var db = config.AddConfig("DatabaseService");
        db.Set("StorageProvider", Provider(backend));
        db.Set("ConnectionString", ado);
        config.AddConfig("EstateService").Set("LocalServiceModule", "OpenSim.Services.EstateService.dll:EstateDataService");
        // The constructor runs the EstateStore migration.
        var service = new EstateDataService(config);
        if (backend != "sqlite")
            Reset(backend, ado);

        var auth = ServiceAuth.Create(config, "EstateService");
        var server = new BaseHttpServer(port) { ListenIPAddress = IPAddress.Loopback };
        server.AddStreamHandler(new EstateServerGetHandler(service, auth));
        server.AddStreamHandler(new EstateServerPostHandler(service, auth));
        server.Start(false, false);
        using var steps = new Steps(port);
        try
        {
            steps.Send("all empty", "GET", "/estates/");
            steps.Send("region missing", "GET", "/estates/estate/?region=" + R1);
            steps.Send("region missing create false", "GET", "/estates/estate/?region=" + R1 + "&create=False");
            steps.Send("region create", "GET", "/estates/estate/?region=" + R1 + "&create=True");
            string id = service.LoadEstateSettings(UUID.Parse(R1), false).EstateID.ToString();
            steps.Send("region again", "GET", "/estates/estate/?region=" + R1 + "&create=true");
            steps.Send("region create word", "GET", "/estates/estate/?region=" + R2 + "&create=yes");
            steps.Send("region bad", "GET", "/estates/estate/?region=not-a-uuid&create=true");
            steps.Send("region braced", "GET", "/estates/estate/?region={" + R1 + "}");
            steps.Send("region key case", "GET", "/estates/estate/?REGION=" + R3 + "&create=true");
            steps.Send("eid", "GET", "/estates/estate/?eid=" + id);
            steps.Send("eid missing", "GET", "/estates/estate/?eid=999");
            steps.Send("eid bad", "GET", "/estates/estate/?eid=abc");
            steps.Send("eid plus space", "GET", "/estates/estate/?eid=+" + id);
            steps.Send("eid plus sign", "GET", "/estates/estate/?eid=%2B" + id);
            steps.Send("estate no query", "GET", "/estates/estate/");
            steps.Send("region before eid", "GET", "/estates/estate/?region=" + R1 + "&eid=999");

            steps.Send("store full", "POST", "/estates/estate/", Full(id, false));
            steps.Send("eid after store", "GET", "/estates/estate/?eid=" + id);
            steps.Send("region after store", "GET", "/estates/estate?region=" + R1);
            steps.Send("name", "GET", "/estates/?name=Fixture%20Estate");
            steps.Send("name case", "GET", "/estates/?name=fixture%20estate");
            steps.Send("name trailing space", "GET", "/estates/?name=Fixture%20Estate%20");
            steps.Send("name missing", "GET", "/estates/?name=Nobody");
            steps.Send("name twice", "GET", "/estates/?name=a&name=Fixture%20Estate");
            steps.Send("name flag", "GET", "/estates/?name");
            steps.Send("owner", "GET", "/estates/?owner=" + Owner);
            steps.Send("owner upper", "GET", "/estates/?owner=" + Owner.ToUpperInvariant());
            steps.Send("owner bad", "GET", "/estates/?owner=nope");
            steps.Send("name before owner", "GET", "/estates/?name=Nobody&owner=" + Owner);

            steps.Send("link", "POST", "/estates/estate/?eid=" + id + "&region=" + R2, "OP=LINK");
            steps.Send("regions", "GET", "/estates/regions/?eid=" + id);
            steps.Send("regions missing", "GET", "/estates/regions/?eid=999");
            steps.Send("regions bad", "GET", "/estates/regions/?eid=x");
            steps.Send("regions no query", "GET", "/estates/regions/");
            steps.Send("link no op", "POST", "/estates/estate/?eid=" + id + "&region=" + R3, "");
            steps.Send("link bad region", "POST", "/estates/estate/?eid=" + id + "&region=nope", "OP=LINK");
            steps.Send("link unknown estate", "POST", "/estates/estate/?eid=999&region=" + R3, "OP=LINK");
            steps.Send("regions unknown estate", "GET", "/estates/regions/?eid=999");
            steps.Send("store with eid", "POST", "/estates/estate/?eid=" + id, Full(id, false));
            steps.Send("store lower op", "POST", "/estates/estate/", "OP=store&EstateID=" + id);

            steps.Send("store unknown estate", "POST", "/estates/estate/", "OP=STORE&EstateID=4242&EstateName=Ghost&EstateManagers=" + Manager);
            steps.Send("eid unknown estate", "GET", "/estates/estate/?eid=4242");
            steps.Send("store bad list", "POST", "/estates/estate/", "OP=STORE&EstateID=" + id + "&EstateManagers=nope");
            steps.Send("store bad bool", "POST", "/estates/estate/", "OP=STORE&EstateID=" + id + "&AllowVoice=1");
            steps.Send("store bad id", "POST", "/estates/estate/", "OP=STORE&EstateID=-1");
            steps.Send("eid after refused", "GET", "/estates/estate/?eid=" + id);
            steps.Send("store deny anonymous", "POST", "/estates/estate/", Full(id, true));
            steps.Send("eid deny anonymous", "GET", "/estates/estate/?eid=" + id);
            steps.Send("store bad bans", "POST", "/estates/estate/", "OP=STORE&EstateID=" + id + "&EstateName=Renamed&EstateOwner=" + Owner + "&EstateBans=notjson");
            steps.Send("eid after bad bans", "GET", "/estates/estate/?eid=" + id);
            steps.Send("store minimal", "POST", "/estates/estate/", "OP=STORE&EstateID=" + id + "&EstateName=Plain&BillableFactor=9&PricePerMeter=3&SunPosition=2");
            steps.Send("eid after minimal", "GET", "/estates/estate/?eid=" + id);
            steps.Send("region three create", "GET", "/estates/estate/?region=" + R3 + "&create=true");

            steps.Send("eid zero", "GET", "/estates/estate/?eid=0");
            steps.Send("store empty list", "POST", "/estates/estate/", "OP=STORE&EstateID=" + id + "&EstateManagers=");
            steps.Send("store bans empty", "POST", "/estates/estate/", "OP=STORE&EstateID=" + id + "&EstateBans=");
            steps.Send("store bans object", "POST", "/estates/estate/", "OP=STORE&EstateID=" + id + "&EstateName=Objects&EstateBans=%7B%7D");
            steps.Send("store bans array", "POST", "/estates/estate/", "OP=STORE&EstateID=" + id + "&EstateName=Arrays&EstateBans=%5B%5D");
            steps.Send("eid after bans array", "GET", "/estates/estate/?eid=" + id);
            steps.Send("store ban text time", "POST", "/estates/estate/", "OP=STORE&EstateID=" + id + "&EstateName=Texts&EstateBans="
                + Uri.EscapeDataString("{\"b\":{\"BannedUserID\":\"" + Banned + "\",\"BanTime\":\"5\"}}"));
            steps.Send("eid after ban text time", "GET", "/estates/estate/?eid=" + id);
            steps.Send("store ban extra field", "POST", "/estates/estate/", "OP=STORE&EstateID=" + id + "&EstateName=Extras&EstateBans="
                + Uri.EscapeDataString("{\"b\":{\"BannedUserID\":\"" + Banned + "\",\"Colour\":\"red\",\"BanTime\":7}}"));
            steps.Send("eid after ban extra field", "GET", "/estates/estate/?eid=" + id);
            steps.Send("store list key", "POST", "/estates/estate/", "OP=STORE&EstateID=" + id + "&EstateName[]=x");
            steps.Send("store unknown key", "POST", "/estates/estate/", "OP=STORE&EstateID=" + id + "&Colour=red&estatename=lower");
            steps.Send("eid after unknown key", "GET", "/estates/estate/?eid=" + id);
            steps.Send("put", "PUT", "/estates/", "OP=STORE");
            steps.Send("delete", "DELETE", "/estates/estate/?eid=" + id);
            steps.Send("prefix path", "GET", "/estatesx");
            steps.Send("deep path", "GET", "/estates/estate/extra?eid=" + id);
            steps.Send("all", "GET", "/estates/");
            steps.Send("all no slash", "GET", "/estates");
            steps.Send("other resource", "GET", "/estates/other");
            steps.Send("post other", "POST", "/estates/other", "OP=STORE");
            steps.Send("post root", "POST", "/estates", "OP=STORE");
            steps.Send("shard get", "GET", "/estates/", null, true);
            steps.Send("shard post", "POST", "/estates/estate/", "OP=STORE&EstateID=" + id, true);
        }
        finally
        {
            server.Stop();
        }
        int count = steps.All.Count;
        int result = Steps.Finish(action, path, "estate", new { pin, backend, steps = steps.All }, count, backend);
        if (file != null)
        {
            try { File.Delete(file); } catch (IOException) { }
        }
        return result;
    }

    // The body EstateDataConnector.StoreEstateSettings sends: ToMap plus OP.
    static string Full(string id, bool denyAnonymous)
    {
        var es = new EstateSettings
        {
            EstateID = uint.Parse(id),
            EstateName = "Fixture Estate",
            AllowLandmark = false,
            ParentEstateID = 7,
            BillableFactor = 1.5f,
            PricePerMeter = 9,
            RedirectGridX = 3,
            RedirectGridY = 4,
            UseGlobalTime = true,
            FixedSun = true,
            SunPosition = 6.25,
            AllowVoice = false,
            DenyAnonymous = denyAnonymous,
            DenyMinors = true,
            TaxFree = true,
            PublicAccess = false,
            AbuseEmail = "abuse@example.org",
            EstateOwner = UUID.Parse(Owner),
            AllowEnvironmentOverride = true,
        };
        es.EstateManagers = new[] { UUID.Parse(Manager) };
        es.EstateAccess = new[] { UUID.Parse(User) };
        es.EstateGroups = new[] { UUID.Parse(Group) };
        es.AllowedExperiences = new[] { UUID.Parse(Allowed) };
        es.KeyExperiences = new[] { UUID.Parse(Key) };
        es.BlockedExperiences = new[] { UUID.Parse(Blocked) };
        es.AddBan(new EstateBan { BannedUserID = UUID.Parse(Banned), BanningUserID = UUID.Parse(Banner), BanTime = 1700000000 });
        es.AddBan(new EstateBan { BannedUserID = UUID.Parse(Owner), BanningUserID = UUID.Parse(Banner), BanTime = 5 });
        Dictionary<string, object> form = es.ToMap();
        form["OP"] = "STORE";
        return ServerUtils.BuildQueryString(form);
    }

    static string Provider(string backend) => backend switch
    {
        "sqlite" => typeof(OpenSim.Data.SQLite.SQLiteEstateStore).Assembly.Location,
        "mysql" => typeof(OpenSim.Data.MySQL.MySQLEstateStore).Assembly.Location,
        _ => typeof(OpenSim.Data.PGSQL.PGSQLEstateStore).Assembly.Location,
    };

    static void Reset(string backend, string ado)
    {
        if (backend == "mysql")
        {
            using var my = new MySqlConnection(ado);
            my.Open();
            foreach (var table in Tables)
                Exec(my, "DELETE FROM " + table);
            Exec(my, "ALTER TABLE estate_settings AUTO_INCREMENT = 101");
            return;
        }
        // TRUNCATE, not DELETE: GetEstatesAll has no ORDER BY, and PostgreSQL
        // returns heap order, which dead rows from an earlier run would shift.
        using var pg = new NpgsqlConnection(ado);
        pg.Open();
        using (var cmd = new NpgsqlCommand("TRUNCATE " + string.Join(", ", Tables), pg))
            cmd.ExecuteNonQuery();
        using var seq = new NpgsqlCommand("ALTER SEQUENCE estate_settings_id RESTART WITH 100", pg);
        seq.ExecuteNonQuery();
    }

    static void Exec(MySqlConnection db, string sql)
    {
        using var cmd = new MySqlCommand(sql, db);
        cmd.ExecuteNonQuery();
    }
}
