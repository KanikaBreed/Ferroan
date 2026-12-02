// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Globalization;
using System.Reflection;
using System.Text.Json;
using OpenMetaverse;
using OpenSim.Data;
using OpenSim.Data.MySQL;
using OpenSim.Data.PGSQL;
using OpenSim.Data.SQLite;
using OpenSim.Framework;

return EstateProgram.Run(args);

static class EstateProgram
{
    const uint EstateId = 120;
    static readonly UUID Region = new UUID("11111111-1111-1111-1111-111111111111");

    public static int Run(string[] args)
    {
        CultureInfo.CurrentCulture = CultureInfo.InvariantCulture;
        CultureInfo.CurrentUICulture = CultureInfo.InvariantCulture;
        if (args.Length == 0)
        {
            Usage();
            return 2;
        }
        try
        {
            switch (args[0])
            {
                case "sqlite-migrate" when args.Length == 2:
                    OpenSqlite(args[1]);
                    return 0;
                case "sqlite-store" when args.Length == 2:
                    Store(OpenSqlite(args[1]));
                    return 0;
                case "sqlite-load" when args.Length == 4:
                    Load(OpenSqlite(args[1]), args[2], args[3]);
                    return 0;
                case "sqlite-dump" when args.Length == 4:
                    Dump(OpenSqlite(args[1]), args[2], args[3]);
                    return 0;
                case "mysql-migrate" when args.Length == 2:
                    OpenMysql(args[1]);
                    return 0;
                case "mysql-store" when args.Length == 2:
                    Store(OpenMysql(args[1]));
                    return 0;
                case "mysql-load" when args.Length == 4:
                    Load(OpenMysql(args[1]), args[2], args[3]);
                    return 0;
                case "mysql-dump" when args.Length == 4:
                    Dump(OpenMysql(args[1]), args[2], args[3]);
                    return 0;
                case "postgres-migrate" when args.Length == 2:
                    OpenPostgres(args[1]);
                    return 0;
                case "postgres-store" when args.Length == 2:
                    Store(OpenPostgres(args[1]));
                    return 0;
                case "postgres-load" when args.Length == 4:
                    Load(OpenPostgres(args[1]), args[2], args[3]);
                    return 0;
                case "postgres-dump" when args.Length == 4:
                    Dump(OpenPostgres(args[1]), args[2], args[3]);
                    return 0;
                default:
                    Usage();
                    return 2;
            }
        }
        catch (Exception error)
        {
            Console.Error.WriteLine(error);
            return 1;
        }
    }

    static void Usage()
    {
        Console.Error.WriteLine("usage: estate-oracle sqlite-migrate <db> | sqlite-store <db> | sqlite-load <db> <region-uuid> <pin> | sqlite-dump <db> <region-uuid> <pin> | mysql-migrate <ado> | mysql-store <ado> | mysql-load <ado> <region-uuid> <pin> | mysql-dump <ado> <region-uuid> <pin> | postgres-migrate <ado> | postgres-store <ado> | postgres-load <ado> <region-uuid> <pin> | postgres-dump <ado> <region-uuid> <pin>");
    }

    static IEstateDataStore OpenSqlite(string path)
    {
        string full = Path.GetFullPath(path);
        var store = new SQLiteEstateStore();
        store.Initialise("Data Source=" + full + ";Version=3;Pooling=False");
        return store;
    }

    static IEstateDataStore OpenMysql(string connection)
    {
        var store = new MySQLEstateStore();
        store.Initialise(connection);
        return store;
    }

    static IEstateDataStore OpenPostgres(string connection)
    {
        var store = new PGSQLEstateStore();
        store.Initialise(connection);
        return store;
    }

    static void Store(IEstateDataStore store)
    {
        EstateSettings settings = store.CreateNewEstate((int)EstateId);
        if (settings.EstateID != EstateId)
            throw new InvalidOperationException("CreateNewEstate did not keep EstateID 120");
        Fill(settings);
        settings.Save();
        if (!store.LinkRegion(Region, (int)settings.EstateID))
            throw new InvalidOperationException("LinkRegion failed");
    }

    // The public setters of UseGlobalTime, FixedSun and SunPosition force the
    // fields off. Store and Load use the private fields.
    static void Fill(EstateSettings settings)
    {
        settings.EstateName = " North Estate ";
        settings.EstateOwner = new UUID("00000000-0000-0000-0000-000000000001");
        settings.AbuseEmail = " abuse@example.com ";
        settings.ParentEstateID = 7;
        settings.PricePerMeter = 3;
        settings.RedirectGridX = 4;
        settings.RedirectGridY = 5;
        // 1.1f is not exact in binary. SQLite stores the double nearest to ToString().
        settings.BillableFactor = 1.1f;
        settings.AllowLandmark = false;
        settings.AllowParcelChanges = false;
        settings.AllowSetHome = false;
        settings.AllowVoice = false;
        settings.AllowDirectTeleport = false;
        settings.PublicAccess = false;
        // AddBan calls IsBanned(id, 32). With DenyAnonymous set, that treats
        // every stored ban as already present and the load drops the rows.
        settings.DenyAnonymous = false;
        settings.DenyIdentified = true;
        settings.DenyTransacted = true;
        settings.AbuseEmailToEstateOwner = true;
        settings.BlockDwell = true;
        settings.EstateSkipScripts = true;
        settings.ResetHomeOnTeleport = true;
        settings.TaxFree = true;
        settings.DenyMinors = true;
        settings.AllowEnvironmentOverride = true;
        SetField(settings, "m_UseGlobalTime", true);
        SetField(settings, "m_FixedSun", true);
        SetField(settings, "m_SunPosition", 1.0d / 3.0d);
        settings.EstateManagers = new[]
        {
            new UUID("00000000-0000-0000-0000-000000000010"),
            new UUID("00000000-0000-0000-0000-000000000011"),
        };
        settings.EstateAccess = new[]
        {
            new UUID("00000000-0000-0000-0000-000000000020"),
            new UUID("00000000-0000-0000-0000-000000000021"),
        };
        settings.EstateGroups = new[]
        {
            new UUID("00000000-0000-0000-0000-000000000030"),
            new UUID("00000000-0000-0000-0000-000000000031"),
        };
        settings.AllowedExperiences = new[] { new UUID("00000000-0000-0000-0000-000000000040") };
        settings.KeyExperiences = new[] { new UUID("00000000-0000-0000-0000-000000000050") };
        settings.BlockedExperiences = new[] { new UUID("00000000-0000-0000-0000-000000000060") };
        settings.EstateBans = new[]
        {
            new EstateBan
            {
                BannedUserID = new UUID("00000000-0000-0000-0000-000000000070"),
                BanningUserID = new UUID("00000000-0000-0000-0000-000000000071"),
                BanTime = 1700000000,
            },
            new EstateBan
            {
                BannedUserID = new UUID("00000000-0000-0000-0000-000000000072"),
                BanningUserID = new UUID("00000000-0000-0000-0000-000000000073"),
                BanTime = 1700000001,
            },
        };
    }

    static void SetField(EstateSettings settings, string name, object value)
    {
        FieldInfo field = typeof(EstateSettings).GetField(
            name,
            BindingFlags.Instance | BindingFlags.NonPublic | BindingFlags.DeclaredOnly);
        if (field == null)
            throw new InvalidOperationException("missing " + name);
        field.SetValue(settings, value);
    }

    static void Load(IEstateDataStore store, string region, string pin)
    {
        EstateSettings settings = Read(store, region, out string[] regions);
        if (settings.EstateID != EstateId
            || settings.EstateName != " North Estate "
            || settings.AbuseEmail != " abuse@example.com "
            || settings.UseGlobalTime != true
            || settings.FixedSun != true
            || settings.SunPosition != (1.0d / 3.0d)
            || settings.BillableFactor != 1.1f
            || settings.ParentEstateID != 7
            || settings.PricePerMeter != 3
            || settings.RedirectGridX != 4
            || settings.RedirectGridY != 5
            || settings.AllowLandmark
            || settings.PublicAccess
            || settings.DenyAnonymous
            || !settings.TaxFree
            || !settings.DenyMinors
            || !settings.AllowEnvironmentOverride
            || settings.EstateManagers.Length != 2
            || settings.EstateAccess.Length != 2
            || settings.EstateGroups.Length != 2
            || settings.AllowedExperiences.Length != 1
            || settings.KeyExperiences.Length != 1
            || settings.BlockedExperiences.Length != 1
            || settings.EstateBans.Length != 2)
        {
            throw new InvalidOperationException("loaded estate is not the canonical row");
        }
        if (regions.Length != 1 || regions[0] != Region.ToString())
            throw new InvalidOperationException("region map is not the canonical region");
        Write(settings, regions, pin);
    }

    static void Dump(IEstateDataStore store, string region, string pin)
    {
        EstateSettings settings = Read(store, region, out string[] regions);
        Write(settings, regions, pin);
    }

    static EstateSettings Read(IEstateDataStore store, string region, out string[] regions)
    {
        UUID id = new UUID(region);
        if (id != Region)
            throw new InvalidOperationException("unexpected region");
        EstateSettings settings = store.LoadEstateSettings(id, false);
        if (settings == null || settings.EstateID == 0)
            throw new InvalidOperationException("no estate for the region");
        regions = Ids(store.GetRegions((int)settings.EstateID));
        return settings;
    }

    static void Write(EstateSettings settings, string[] regions, string pin)
    {
        var dump = new EstateDump
        {
            pin = pin,
            estate_id = settings.EstateID,
            regions = regions,
            name = settings.EstateName,
            owner = settings.EstateOwner.ToString(),
            abuse_email = settings.AbuseEmail,
            parent_estate_id = settings.ParentEstateID,
            price_per_meter = settings.PricePerMeter,
            redirect_grid_x = settings.RedirectGridX,
            redirect_grid_y = settings.RedirectGridY,
            billable_factor = settings.BillableFactor,
            sun_position = settings.SunPosition,
            allow_landmark = settings.AllowLandmark,
            allow_parcel_changes = settings.AllowParcelChanges,
            allow_set_home = settings.AllowSetHome,
            use_global_time = settings.UseGlobalTime,
            fixed_sun = settings.FixedSun,
            allow_voice = settings.AllowVoice,
            allow_direct_teleport = settings.AllowDirectTeleport,
            deny_anonymous = settings.DenyAnonymous,
            deny_identified = settings.DenyIdentified,
            deny_transacted = settings.DenyTransacted,
            abuse_email_to_estate_owner = settings.AbuseEmailToEstateOwner,
            block_dwell = settings.BlockDwell,
            estate_skip_scripts = settings.EstateSkipScripts,
            reset_home_on_teleport = settings.ResetHomeOnTeleport,
            tax_free = settings.TaxFree,
            public_access = settings.PublicAccess,
            deny_minors = settings.DenyMinors,
            allow_environment_override = settings.AllowEnvironmentOverride,
            managers = Ids(settings.EstateManagers),
            users = Ids(settings.EstateAccess),
            groups = Ids(settings.EstateGroups),
            allowed_experiences = Ids(settings.AllowedExperiences),
            key_experiences = Ids(settings.KeyExperiences),
            blocked_experiences = Ids(settings.BlockedExperiences),
            bans = settings.EstateBans
                .Select(ban => new BanDump
                {
                    banned = ban.BannedUserID.ToString(),
                    banner = ban.BanningUserID.ToString(),
                    time = ban.BanTime,
                })
                .OrderBy(ban => ban.banned, StringComparer.Ordinal)
                .ThenBy(ban => ban.time)
                .ThenBy(ban => ban.banner, StringComparer.Ordinal)
                .ToArray(),
        };
        Console.WriteLine(JsonSerializer.Serialize(dump));
    }

    static string[] Ids(IEnumerable<UUID> ids)
    {
        return ids.Select(id => id.ToString()).OrderBy(id => id, StringComparer.Ordinal).ToArray();
    }

    sealed class EstateDump
    {
        public string pin { get; set; }
        public uint estate_id { get; set; }
        public string[] regions { get; set; }
        public string name { get; set; }
        public string owner { get; set; }
        public string abuse_email { get; set; }
        public uint parent_estate_id { get; set; }
        public int price_per_meter { get; set; }
        public int redirect_grid_x { get; set; }
        public int redirect_grid_y { get; set; }
        public double billable_factor { get; set; }
        public double sun_position { get; set; }
        public bool allow_landmark { get; set; }
        public bool allow_parcel_changes { get; set; }
        public bool allow_set_home { get; set; }
        public bool use_global_time { get; set; }
        public bool fixed_sun { get; set; }
        public bool allow_voice { get; set; }
        public bool allow_direct_teleport { get; set; }
        public bool deny_anonymous { get; set; }
        public bool deny_identified { get; set; }
        public bool deny_transacted { get; set; }
        public bool abuse_email_to_estate_owner { get; set; }
        public bool block_dwell { get; set; }
        public bool estate_skip_scripts { get; set; }
        public bool reset_home_on_teleport { get; set; }
        public bool tax_free { get; set; }
        public bool public_access { get; set; }
        public bool deny_minors { get; set; }
        public bool allow_environment_override { get; set; }
        public string[] managers { get; set; }
        public string[] users { get; set; }
        public string[] groups { get; set; }
        public string[] allowed_experiences { get; set; }
        public string[] key_experiences { get; set; }
        public string[] blocked_experiences { get; set; }
        public BanDump[] bans { get; set; }
    }

    sealed class BanDump
    {
        public string banned { get; set; }
        public string banner { get; set; }
        public int time { get; set; }
    }
}
