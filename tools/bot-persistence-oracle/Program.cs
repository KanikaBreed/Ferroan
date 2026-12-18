// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// Bot persistence oracle for Q632: the file the pinned BotPersistenceManager
// creates, the schema it creates in it, the three caps it enforces, the TTL
// arithmetic it runs and the error codes it answers with.
//
// Compiles the pinned BotPersistenceManager.cs (the way tools/npc-oracle
// compiles NPCModule.cs) against the world doubles in Stubs.cs, runs its real
// `Initialize` over one configuration per scenario, and — for the cap, TTL and
// appearance scenarios — drives the real `SetPersistent` (250-380) and
// `TouchHeartbeat` (528-555) over those doubles so the pin writes its own rows
// into a real SQLite file, which a second connection then reads back. Nothing
// here reimplements the manager: the schema comes out of `PRAGMA table_info` and
// `sqlite_master` on the file the pin created, the caps come out of the code the
// pin's own `CheckCapacityLimits` (599-647) returned, and the TTLs come out of
// the `created_at`/`expires_at` pair the pin's own INSERT (358-361) stored.
//
// Every value the run draws at runtime is recorded as a relation, never as a
// literal: the born instants behind `created_at`/`updated_at`/`expires_at` are
// inputs the scenarios do not control, so the fixture records that one expiry is
// its creation plus the default TTL and that a stored timestamp parses back and
// re-formats identically, never the timestamp. The database file name carries a
// region id this tool chooses as a fixed literal, so the name is stable while its
// directory — `AppDomain.CurrentDomain.BaseDirectory` plus whatever
// `DatabaseFile` resolves against — is recorded only as a relation.
//
// It writes fixtures/bot-persistence/. Ordinary `cargo xtask check` does not run
// it. See README.md.

using System.Data;
using System.Data.SQLite;
using System.Globalization;
using System.Reflection;
using System.Security.Cryptography;
using System.Text;
using Nini.Config;
using Nini.Ini;
using OpenMetaverse;
using OpenMetaverse.StructuredData;
using OpenSim.Framework;
using OpenSim.Region.Framework.Scenes;
using OpenSim.Region.OptionalModules.World.NPC;

static class BotPersistenceOracle
{
    const string StoreFile = "store.txt";
    const string StoreDigestFile = "store-digest.txt";

    // The ids every scenario uses, chosen as fixed literals so the database file
    // name is the same on every run. The region id is the one the pin interpolates
    // into the per-region name at BotPersistenceManager.cs 152.
    static readonly UUID RegionID = UUID.Parse("00000632-0000-4000-8000-000000a00001");
    const string RegionName = "Q632-Oracle";

    // The `[BotPersistence]` section text each scenario hands the real Nini. The
    // six configuration scenarios record it into the fixture as `section_text`, so
    // a consumer compares its own resolver against the text the pin actually ran
    // on rather than against a transcription of it.
    const string SectionAbsent = "[Terrain]\n    InitialTerrain = \"pinhead-island\"\n";
    const string EnabledFalseSection = "[BotPersistence]\n    Enabled = false\n";
    const string EnabledKeyAbsent = "[BotPersistence]\n\n[Terrain]\n    InitialTerrain = \"pinhead-island\"\n";
    const string SectionLowerMissSection = "[botpersistence]\n    Enabled = true\n";
    const string Defaults = "[BotPersistence]\n    Enabled = true\n";
    const string ZeroTtl = "[BotPersistence]\n    Enabled = true\n    DefaultTTL = 0\n";
    const string Explicit =
        "[BotPersistence]\n"
        + "    Enabled = true\n"
        + "    DatabaseFile = custom.db\n"
        + "    MaxPerParcel = 3\n"
        + "    MaxPerOwner = 4\n"
        + "    MaxPerRegion = 5\n"
        + "    SeparateAgentPool = true\n"
        + "    DefaultTTL = 600\n"
        + "    PositionSaveInterval = 7\n"
        + "    CleanupInterval = 8\n"
        + "    RespawnRate = 9\n";

    const string DefaultDatabaseFile = "botpersistence.db";
    const string CustomDatabaseFile = "custom.db";

    /// <summary>
    /// A configured name that is entirely extension. <c>Path.GetExtension</c>
    /// scans back to the last `.` with no dotfile case, so the stem is empty and
    /// the pin's join at 151-152 writes `_<RegionID>.hidden`. The section that
    /// asks for it is the default section plus this one key.
    /// </summary>
    const string DotfileDatabaseFile = ".hidden";
    const string DotfileSection = "[BotPersistence]\n    Enabled = true\n    DatabaseFile = .hidden\n";

    // The marker words the appearance-data scenario puts in three different looks.
    // No one is a substring of another and none shares a prefix with the OSD key
    // the double writes it under, so a match can only come from the value.
    const string MarkerAlfa = "q632-alfa-look";
    const string MarkerBeta = "q632-beta-look";
    const string MarkerOwner = "q632-owner-look";
    const string MarkerRow = "q632-row-look";

    // The `row-columns` scenario's values. Every one is distinct from every other
    // and from the values the other scenarios use, so a bind that lands in the
    // wrong column cannot be read back as the right one, and every one is exactly
    // representable in a float, so what SQLite stores is what this file asked for.
    const string RowFirst = "Q632-First";
    const string RowLast = "Q632-Last";
    const float RowOffsetX = 12.5f;
    const float RowPositionY = 25.25f;
    const float RowPositionZ = 300.75f;
    const float RowRotationX = 0.5f;
    const float RowRotationY = 0.25f;
    const float RowRotationZ = 0.125f;
    const float RowRotationW = 0.0625f;

    // The three configured file names `dotfile-database` does not cover.
    const string TrailingDatabaseFile = "trailing.";
    const string DotsDatabaseFile = "a..b";
    const string ParentDatabaseFile = "..";

    // The two configured names D251 records as divergences for which the pin
    // creates no file, so neither leaves a base name to read off disk: the empty
    // value makes the join at 151-152 build a path above the base directory, and
    // `data/` one inside a directory SQLite will not create. Their pin-side column
    // is recorded from the four `Path` calls 147-150 makes, replayed here on the
    // runtime the pin runs on.
    const string EmptyDatabaseFile = "";
    const string TrailingSeparatorDatabaseFile = "data/";

    // The six classes of configured `DatabaseFile` the connect-string scenario
    // runs, as (fixture label, the ini value text an operator writes, the
    // configured name Nini is expected to hand the manager). The last column is
    // cross-checked against the manager's own `m_databasePath` at generation
    // time rather than assumed: `;` starts a comment in Nini, so the unquoted
    // case never reaches the path and the quoted one does, and which of the two
    // an operator's text is is Nini's answer, not this file's.
    static readonly (string Label, string IniText, string Configured)[] ConnectCases =
    {
        ("question", "bots?v2.db", "bots?v2.db"),
        ("percent", "50%2Ff.db", "50%2Ff.db"),
        ("hash", "bots#v2.db", "bots#v2.db"),
        ("badescape", "50%off.db", "50%off.db"),
        ("semicolon", "bots;x.db", "bots"),
        ("quotedsemicolon", "\"bots;x.db\"", "bots;x.db"),
    };

    /// <summary>
    /// The four columns the run draws at runtime. They are recorded as relations by
    /// `ttl` and `appearance-data` and never as literals, so `row-columns` skips
    /// them and `columns_dumped` shows the skip.
    /// </summary>
    static readonly string[] DrawnColumns = { "created_at", "updated_at", "expires_at", "appearance_data" };

    /// <summary>The columns `persistent_bots` has at this pin: 22 in the insert's list plus `deactivation_reason`.</summary>
    const int ColumnCount = 23;

    /// <summary>What a NULL column reads as in the fixture.</summary>
    const string NullText = "<null>";

    // The difference between two "o" timestamps is compared in ticks, not seconds,
    // so the comparison is exact rather than a float tolerance.
    const long TicksPerSecond = 10_000_000L;

    // `TouchHeartbeat` draws `DateTime.UtcNow` twice — once for the expiry at
    // BotPersistenceManager.cs 536 and once for `updated_at` at 543 — so its two
    // stored columns are not exactly one TTL apart and its relation is a bounded
    // one. Every other TTL relation here is exact, because `SetPersistent` draws
    // `now` once at 288 and derives both columns from that single value.
    const double HeartbeatToleranceSeconds = 10.0;

    static uint CreateObjectsFlag;

    static int Main(string[] args)
    {
        if (args.Length != 4 || (args[0] != "generate" && args[0] != "verify")
            || args[2] != "--revision")
        {
            Console.Error.WriteLine("usage: BotPersistenceOracle generate|verify <directory> --revision <40 hex>");
            return 2;
        }
        string directory = Path.GetFullPath(args[1]);
        string revision = args[3];
        if (revision.Length != 40 || revision.Any(ch => !Uri.IsHexDigit(ch)))
        {
            Console.Error.WriteLine("revision must be 40 hex characters");
            return 1;
        }
        try
        {
            // The two parcel bits the pin casts at 582 and 587. They are OpenMetaverse's
            // enum, not the pin's: `enum ParcelFlags` is defined nowhere under the
            // Pin10 Source/ tree, so the values are read out of the assembly rather
            // than transcribed. Printed here because the fixture records no literal
            // for them and the README quotes this run.
            CreateObjectsFlag = (uint)ParcelFlags.CreateObjects;
            Console.WriteLine(
                "parcel flags (UtopiaSkye.OpenMetaverse 1.2.9, OpenMetaverse.ParcelFlags): "
                + "CreateObjects " + CreateObjectsFlag.ToString(CultureInfo.InvariantCulture)
                + " CreateGroupObjects " + ((uint)ParcelFlags.CreateGroupObjects).ToString(CultureInfo.InvariantCulture));
            if (args[0] == "generate")
                Generate(directory, revision);
            else
                Verify(directory, revision);
        }
        catch (Exception exception)
        {
            Console.Error.WriteLine(exception.Message);
            return 1;
        }
        return 0;
    }

    static void Generate(string directory, string revision)
    {
        string store = Render(revision);
        string scratch = directory + ".partial";
        if (Directory.Exists(scratch))
            Directory.Delete(scratch, true);
        Directory.CreateDirectory(scratch);
        File.WriteAllText(Path.Combine(scratch, StoreFile), store);
        File.WriteAllText(Path.Combine(scratch, StoreDigestFile), Sha256Line(store));
        Publish(scratch, directory);
        Directory.Delete(scratch, true);
        Console.WriteLine("generate: " + ScenarioCount(store)
            + " scenarios over the pinned BotPersistenceManager written to " + directory);
    }

    static void Verify(string directory, string revision)
    {
        string rendered = Render(revision);
        Compare(directory, StoreFile, StoreDigestFile, ReadStore(directory), rendered);
        Console.WriteLine("verify: " + ScenarioCount(rendered)
            + " scenarios over the pinned BotPersistenceManager match the pin");
    }

    /// <summary>
    /// How many `scenario` blocks the rendered fixture carries. Counted off the
    /// text rather than written as a literal, so adding a scenario to `Render`
    /// cannot leave this line reporting the number it used to write.
    /// </summary>
    static int ScenarioCount(string store)
    {
        int count = 0;
        foreach (string line in store.Split('\n'))
        {
            if (line.StartsWith("scenario ", StringComparison.Ordinal))
                count++;
        }
        return count;
    }

    /// <summary>
    /// One fixture file against what this run recorded: the committed bytes, then
    /// the digest, naming the first differing line so a drift is findable.
    /// </summary>
    static void Compare(string directory, string file, string digestFile, string expected, string actual)
    {
        if (expected != actual)
        {
            string[] left = expected.Split('\n');
            string[] right = actual.Split('\n');
            for (int index = 0; index < Math.Min(left.Length, right.Length); index++)
            {
                if (left[index] != right[index])
                {
                    throw new InvalidOperationException(
                        $"{file} line {index + 1} differs\ncommitted: {left[index]}\nrecorded:  {right[index]}");
                }
            }
            throw new InvalidOperationException($"{file} length differs");
        }
        string digest = File.ReadAllText(Path.Combine(directory, digestFile));
        if (digest != Sha256Line(actual))
            throw new InvalidOperationException($"{digestFile} does not match {file}");
    }

    static void Publish(string scratch, string directory)
    {
        Directory.CreateDirectory(directory);
        foreach (string name in new[] { StoreFile, StoreDigestFile })
        {
            string from = Path.Combine(scratch, name);
            string to = Path.Combine(directory, name);
            if (File.Exists(to))
                File.Delete(to);
            File.Copy(from, to);
        }
    }

    static string Sha256Line(string text)
    {
        byte[] hash = SHA256.HashData(Encoding.UTF8.GetBytes(text));
        return Convert.ToHexString(hash).ToLowerInvariant() + "\n";
    }

    static string ReadStore(string directory) => File.ReadAllText(Path.Combine(directory, StoreFile));

    // --- the fixture ---------------------------------------------------------

    /// <summary>
    /// The fixture text: the stack, the compiled pin sources, the doubles, the
    /// pinned methods this run, and one block per scenario.
    /// </summary>
    static string Render(string revision)
    {
        Lines lines = new();
        lines.Header("pin", revision);
        lines.Header("nini", "0.9.2.16");
        lines.Header("openmetaverse", "1.2.9");
        lines.Header("sqlite", "System.Data.SQLite 2.0.4 + SQLite 3.54.1");
        lines.Header("source", "Source/OpenSim.Region.OptionalModules/World/NPC/BotPersistenceManager.cs");
        lines.Header("source", "Source/OpenSim.Framework/EntityTransferContext.cs");
        lines.Header(
            "doubles",
            "VersionInfo LoggerProvider CapturingLogger RegionInfo EstateSettings AvatarAppearance "
            + "LandData ILandObject IClientAPI ILandChannel INPCModule Scene ScenePresence "
            + "SceneObjectPart StubClient StubParcel StubLandObject StubLandChannel BotManager");
        lines.Header(
            "sender",
            "BotPersistenceManager.Initialize BotPersistenceManager.InitializeDatabase "
            + "BotPersistenceManager.IsEnabled BotPersistenceManager.SetPersistent "
            + "BotPersistenceManager.TouchHeartbeat BotPersistenceManager.CheckCapacityLimits "
            + "BotPersistenceManager.RemovePersistent "
            + "BotPersistenceManager.CheckRezRights BotPersistError "
            + "BotPersistenceManager.RunCleanup BotPersistenceManager.SaveAllPositions "
            + "BotPersistenceManager.ListActiveBots BotPersistenceManager.ClearAllPersistentBots "
            + "BotPersistenceManager.ClearOwnerPersistentBots BotPersistenceManager.DeactivateRecord "
            + "BotPersistenceManager.MarkAppearanceDirty BotPersistenceManager.LoadPersistentBots "
            + "BotPersistenceManager.ValidateForRespawn BotPersistenceManager.UpdateBotIDInDb");
        lines.Header("module-section", "[BotPersistence]");

        ErrorCodes(lines);
        SectionMissing(lines);
        EnabledFalse(lines);
        EnabledKeyMissing(lines);
        SectionLowerMiss(lines);
        DefaultsScenario(lines);
        ExplicitValues(lines);
        DotfileDatabase(lines);
        Removal(lines);
        RowColumns(lines);
        FileNameSplit(lines);
        ConnectString(lines);
        SchemaColumns(lines);
        CapsDefaults(lines);
        CapsConfigured(lines);
        Ttl(lines);
        AppearanceData(lines);
        CleanupPass(lines);
        SavePositionsPass(lines);
        ListClearPass(lines);
        RespawnPass(lines);

        return lines.ToString();
    }

    /// <summary>
    /// Scenario 1: the eight error constants, read out of the compiled pin by
    /// reflection rather than transcribed (BotPersistenceManager.cs 33-43).
    /// </summary>
    static void ErrorCodes(Lines lines)
    {
        lines.Scenario("error-codes");
        lines.Value("ok", ErrorCode("OK"));
        lines.Value("not_found", ErrorCode("NOT_FOUND"));
        lines.Value("no_permission", ErrorCode("NO_PERMISSION"));
        lines.Value("parcel_cap", ErrorCode("PARCEL_CAP"));
        lines.Value("owner_cap", ErrorCode("OWNER_CAP"));
        lines.Value("region_cap", ErrorCode("REGION_CAP"));
        lines.Value("disabled", ErrorCode("DISABLED"));
        lines.Value("already", ErrorCode("ALREADY"));
    }

    static string ErrorCode(string field)
    {
        FieldInfo info = typeof(BotPersistError).GetField(field, BindingFlags.Public | BindingFlags.Static);
        if (info == null)
            throw new InvalidOperationException(
                $"BotPersistError.{field} is not a public static field of the compiled pin");
        return Convert.ToString(
            info.GetRawConstantValue(), CultureInfo.InvariantCulture) ?? "?";
    }

    /// <summary>
    /// Scenario 2: an ini with no `[BotPersistence]` section at all. The pin takes
    /// the 121-127 branch, logs the missing-section line and returns before it
    /// reads a single key, so no database file is created.
    /// </summary>
    static void SectionMissing(Lines lines)
    {
        using Rig rig = NewRig(SectionAbsent);
        lines.Scenario("section-missing");
        lines.Value("section_text", Escape(SectionAbsent));
        lines.Flag("enabled", rig.Enabled);
        lines.Flag("file_created", rig.FileCreated);
        lines.Value("log_messages", rig.LogCount);
        lines.Flag("log_is_missing_section", rig.LoggedMissingSection);
        lines.Flag("log_is_disabled_in_config", rig.LoggedDisabledInConfig);
    }

    /// <summary>
    /// Scenario 3: the section present with `Enabled = false`. The pin takes the
    /// 129-134 branch and logs "Disabled in config." — a different line from
    /// scenario 2's, which is what tells the two branches apart.
    /// </summary>
    static void EnabledFalse(Lines lines)
    {
        using Rig rig = NewRig(EnabledFalseSection);
        lines.Scenario("enabled-false");
        lines.Value("section_text", Escape(EnabledFalseSection));
        lines.Flag("enabled", rig.Enabled);
        lines.Flag("file_created", rig.FileCreated);
        lines.Value("log_messages", rig.LogCount);
        lines.Flag("log_is_disabled_in_config", rig.LoggedDisabledInConfig);
        lines.Flag("log_is_missing_section", rig.LoggedMissingSection);
    }

    /// <summary>
    /// Scenario 4: the section present and `Enabled` absent. Nini's
    /// `GetBoolean("Enabled", false)` at 129 supplies the default, so this lands
    /// on the same 130-134 branch as scenario 3 — and the log line says which one,
    /// because a section Nini did not find would log scenario 2's line instead.
    /// </summary>
    static void EnabledKeyMissing(Lines lines)
    {
        using Rig rig = NewRig(EnabledKeyAbsent);
        lines.Scenario("enabled-key-missing");
        lines.Value("section_text", Escape(EnabledKeyAbsent));
        lines.Flag("enabled", rig.Enabled);
        lines.Flag("file_created", rig.FileCreated);
        lines.Value("log_messages", rig.LogCount);
        lines.Flag("log_is_disabled_in_config", rig.LoggedDisabledInConfig);
        lines.Flag("log_is_missing_section", rig.LoggedMissingSection);
    }

    /// <summary>
    /// Scenario 5: the section spelled `[botpersistence]`. Nini matches a section
    /// name exactly, as fixtures/npc/config.txt's `section-lower-miss` records for
    /// `[NPC]`, so `Configs["BotPersistence"]` at 121 answers null and the pin
    /// takes the missing-section branch — `Enabled = true` inside the lowercase
    /// section changes nothing.
    /// </summary>
    static void SectionLowerMiss(Lines lines)
    {
        using Rig rig = NewRig(SectionLowerMissSection);
        lines.Scenario("section-lower-miss");
        lines.Value("section_text", Escape(SectionLowerMissSection));
        lines.Flag("enabled", rig.Enabled);
        lines.Flag("file_created", rig.FileCreated);
        lines.Value("log_messages", rig.LogCount);
        lines.Flag("log_is_missing_section", rig.LoggedMissingSection);
        lines.Flag("log_is_disabled_in_config", rig.LoggedDisabledInConfig);
    }

    /// <summary>
    /// Scenario 6: `Enabled = true` and nothing else. The nine values below are
    /// read back out of the private fields the 136-144 reads assign, which is the
    /// Q627 pattern and the only way to tell a resolved default from a field the
    /// pin never touched: `m_databasePath` holds the raw config value, while the
    /// per-region name the pin builds at 147-152 is a local, so it is recorded as
    /// the created file's base name and as a relation about its directory.
    /// </summary>
    static void DefaultsScenario(Lines lines)
    {
        using Rig rig = NewRig(Defaults);
        Require(rig.Enabled && rig.Initialized, "the defaults section did not initialise the manager");
        lines.Scenario("defaults");
        lines.Value("section_text", Escape(Defaults));
        WriteNine(lines, rig);
        lines.Flag("enabled", rig.Enabled);
        lines.Flag("initialized", rig.Initialized);
        lines.Flag("file_created", rig.FileCreated);
        lines.Value("journal_mode", rig.JournalMode());
        lines.Value("db_basename", rig.CreatedBaseName);
        lines.Flag("db_dir_matches_resolved", rig.DirMatchesResolved);
    }

    /// <summary>
    /// Scenario 7: every key set to a distinct non-default value. This is what
    /// proves each of the nine reads at 136-144 is a read and not a field the pin
    /// never assigns: with `MaxPerParcel = 3` beside a field initial of 10, the
    /// field can only hold 3 if the key was read.
    /// </summary>
    static void ExplicitValues(Lines lines)
    {
        using Rig rig = NewRig(Explicit, CustomDatabaseFile);
        Require(rig.Enabled && rig.Initialized, "the explicit section did not initialise the manager");
        lines.Scenario("explicit-values");
        lines.Value("section_text", Escape(Explicit));
        WriteNine(lines, rig);
        lines.Flag("enabled", rig.Enabled);
        lines.Flag("initialized", rig.Initialized);
        lines.Flag("file_created", rig.FileCreated);
        lines.Value("db_basename", rig.CreatedBaseName);
        lines.Flag("db_dir_matches_resolved", rig.DirMatchesResolved);
    }

    /// <summary>
    /// Scenario 7b: a configured <c>DatabaseFile</c> that is entirely extension.
    /// The join at 146-152 takes the stem from <c>GetFileNameWithoutExtension</c>
    /// and the extension from <c>GetExtension</c>, and neither has a dotfile case,
    /// so `.hidden` answers an empty stem and `.hidden` as the extension. The
    /// recorded <c>db_basename</c> is read off the file the pin actually created
    /// in the base directory, which is why this scenario exists: a port that
    /// treated the leading dot as part of the name would write `.hidden_<id>` and
    /// leave this scenario with nothing to find.
    /// </summary>
    static void DotfileDatabase(Lines lines)
    {
        using Rig rig = NewRig(DotfileSection, DotfileDatabaseFile);
        Require(rig.Enabled && rig.Initialized, "the dotfile section did not initialise the manager");
        lines.Scenario("dotfile-database");
        lines.Value("database_file", rig.ReadString("m_databasePath"));
        lines.Flag("enabled", rig.Enabled);
        lines.Flag("initialized", rig.Initialized);
        lines.Flag("file_created", rig.FileCreated);
        lines.Value("db_basename", rig.CreatedBaseName);
        lines.Flag("db_dir_matches_resolved", rig.DirMatchesResolved);
    }

    /// <summary>
    /// Scenario 7c: the pinned `RemovePersistent` (385-422), which nothing else
    /// here runs. Its DELETE is `WHERE bot_id = @id` (400-405), so removing one
    /// bot leaves the others standing — the observable a port can get wrong
    /// without its own code changing at all, and the reason this scenario counts
    /// rows per bot rather than counting the table.
    /// <para>
    /// The order the pin tests in is recorded beside it. Permission is 389 and
    /// the set test is 392-396, so a caller that does not own the bot is answered
    /// NOT_FOUND while the bot *is* persistent: `wrong_owner_code` is -1 with
    /// `wrong_owner_bot_rows` still 1. Had the set test run first, bot 3 would
    /// have been found, deleted and answered OK. That is the other half of the
    /// `ALREADY`-before-permission gap `SetPersistent` has at 256-263, recorded
    /// in docs/found/Q632.md: the two doors disagree about which check comes
    /// first, and only this one leaks nothing.
    /// </para>
    /// <para>
    /// Rows inserted: bots 1 and 2 under owner 1 on parcel 1, bot 3 under owner 2
    /// on parcel 1. Bot 1 is removed and then removed again; bot 3 is addressed by
    /// an owner that does not hold it.
    /// </para>
    /// </summary>
    static void Removal(Lines lines)
    {
        long rowsAfterThreeSets;
        int removeCode;
        long removedBotRows;
        long otherBotRows;
        long removedRegionRows;
        int repeatCode;
        long repeatRemovedBotRows;
        int wrongOwnerCode;
        long wrongOwnerBotRows;
        using (Rig rig = NewRig(Defaults))
        {
            Require(rig.Enabled && rig.Initialized, "the removal sub-run did not initialise the manager");
            Require(AddBot(rig, 1, 1, 1, 600) == BotPersistError.OK, "bot 1 was not persisted");
            Require(AddBot(rig, 2, 1, 1, 600) == BotPersistError.OK, "bot 2 was not persisted");
            Require(AddBot(rig, 3, 2, 1, 600) == BotPersistError.OK, "bot 3 was not persisted");
            rowsAfterThreeSets = rig.CountRegion(RegionID.ToString());
            Require(rowsAfterThreeSets == 3, "the removal sub-run did not leave three rows");

            removeCode = rig.Manager.RemovePersistent(BotId(1), OwnerId(1));
            Require(removeCode == BotPersistError.OK, "the pinned RemovePersistent did not answer OK");
            removedBotRows = rig.CountBot(BotId(1));
            otherBotRows = rig.CountBot(BotId(2));
            removedRegionRows = rig.CountRegion(RegionID.ToString());

            // Bot 1 still has its owner in the doubled BotManager, so 389 passes
            // and 392-396 is the test that answers.
            repeatCode = rig.Manager.RemovePersistent(BotId(1), OwnerId(1));
            repeatRemovedBotRows = rig.CountBot(BotId(1));

            // Bot 3 is persistent and owned by owner 2, so this caller fails 389.
            wrongOwnerCode = rig.Manager.RemovePersistent(BotId(3), OwnerId(1));
            wrongOwnerBotRows = rig.CountBot(BotId(3));
        }

        int disabledCode;
        using (Rig off = NewRig(EnabledFalseSection))
        {
            Require(!off.Enabled, "the disabled sub-run was enabled");
            disabledCode = off.Manager.RemovePersistent(BotId(1), OwnerId(1));
        }

        lines.Scenario("remove-persistent");
        lines.Value("rows_after_three_sets", rowsAfterThreeSets);
        lines.Value("remove_code", removeCode);
        lines.Value("removed_bot_rows", removedBotRows);
        lines.Value("other_bot_rows", otherBotRows);
        lines.Value("removed_region_rows", removedRegionRows);
        lines.Value("repeat_remove_code", repeatCode);
        lines.Value("repeat_removed_bot_rows", repeatRemovedBotRows);
        lines.Value("wrong_owner_code", wrongOwnerCode);
        lines.Value("wrong_owner_bot_rows", wrongOwnerBotRows);
        lines.Value("disabled_code", disabledCode);
    }

    /// <summary>
    /// Scenario 7d: every column of one row, dumped from the row the pinned
    /// `SetPersistent` wrote. The insert at 318-364 names 22 of the table's 23
    /// columns — it omits `deactivation_reason` — and binds 21 of them in a
    /// fixed order; the one it does not bind is `active`, which takes the SQL
    /// literal `1` at 336. `tags` and `custom_data` are bound rather than literal
    /// even though both usually carry `DBNull.Value` (355-357), so 22 named
    /// columns, 21 binds and one literal is the whole arithmetic. Nine of those
    /// binds are read from the presence, the two names, the
    /// three position components and the four rotation components, and are written
    /// to columns no other scenario here reads back; the two creator keys come
    /// from the method's arguments. A transposed bind keeps every one of those
    /// scenarios green while writing rows
    /// the cleanup pass and Q633's respawn read, so this scenario gives each of
    /// them a value this tool chose and distinct from every other, and records
    /// which column each landed in.
    /// <para>
    /// The four columns the run draws — `created_at`, `updated_at`, `expires_at`
    /// and `appearance_data` — are excluded from the dump and recorded as
    /// relations by `ttl` and `appearance-data`. `columns_dumped` carries the
    /// names that were, so a column added to the table shows up as a name this
    /// scenario does not have a value for rather than going unmentioned.
    /// </para>
    /// <para>
    /// Rows inserted: bot 1 under owner 1 on parcel 1, at an explicit position
    /// inside that parcel's band and an explicit non-identity rotation, named
    /// <see cref="RowFirst"/> and <see cref="RowLast"/>.
    /// </para>
    /// </summary>
    static void RowColumns(Lines lines)
    {
        using Rig rig = NewRig(Defaults);
        Require(rig.Enabled && rig.Initialized, "the row-column sub-run did not initialise the manager");
        int code = AddBotWith(
            rig, 1, 1, 1, 600,
            RowFirst, RowLast,
            RowOffsetX, RowPositionY, RowPositionZ,
            new Quaternion(RowRotationX, RowRotationY, RowRotationZ, RowRotationW));
        Require(code == BotPersistError.OK, "the row-column sub-run did not persist its bot");

        (string[] names, string[] values) = ReadRow(rig, BotId(1));
        string[] keptNames = new string[names.Length];
        string[] keptValues = new string[names.Length];
        int kept = 0;
        int drawn = 0;
        for (int index = 0; index < names.Length; index++)
        {
            if (Array.IndexOf(DrawnColumns, names[index]) >= 0)
            {
                drawn++;
                continue;
            }
            keptNames[kept] = names[index];
            keptValues[kept] = values[index];
            kept++;
        }
        Require(
            names.Length == ColumnCount && drawn == DrawnColumns.Length,
            $"the row has {names.Length} columns and {drawn} drawn ones, expected {ColumnCount} and {DrawnColumns.Length}");

        lines.Scenario("row-columns");
        lines.Value("columns_dumped", string.Join(' ', keptNames, 0, kept));
        lines.Value("column_count_dumped", kept);
        for (int index = 0; index < kept; index++)
            lines.Value("column_" + keptNames[index], keptValues[index]);
    }

    /// <summary>
    /// Scenario 7e: the 149-152 path arithmetic for the five awkward configured
    /// names. The three that create a file have their base name read off the file
    /// the pinned `Initialize` really wrote, not derived; the two that create none
    /// — an empty value and `data/` — have their pin-side column taken from a
    /// replay of the same four `Path` calls, cross-checked at generation time
    /// against the three files that were created. `trailing.` and `a..b` are names
    /// where Ferroan and the pin agree; `..`, the empty value and `data/` are the
    /// three D251 records as divergences, and their directory and file name are
    /// the pin's column.
    /// </summary>
    static void FileNameSplit(Lines lines)
    {
        bool trailingCreated;
        string trailing;
        bool dotsCreated;
        string dots;
        bool parentCreated;
        string parent;
        (string TrailingDirname, string TrailingFilename) = PinPathParts(TrailingDatabaseFile);
        (string DotsDirname, string DotsFilename) = PinPathParts(DotsDatabaseFile);
        (string ParentDirname, string ParentFilename) = PinPathParts(ParentDatabaseFile);
        (string EmptyDirname, string EmptyFilename) = PinPathParts(EmptyDatabaseFile);
        (string SeparatorDirname, string SeparatorFilename) =
            PinPathParts(TrailingSeparatorDatabaseFile);
        using (Rig rig = NewRig(SectionFor(TrailingDatabaseFile), TrailingDatabaseFile))
        {
            Require(rig.Enabled && rig.Initialized, "the trailing-dot sub-run did not initialise");
            trailingCreated = rig.FileCreated;
            trailing = rig.CreatedBaseName;
        }
        using (Rig rig = NewRig(SectionFor(DotsDatabaseFile), DotsDatabaseFile))
        {
            Require(rig.Enabled && rig.Initialized, "the double-dot sub-run did not initialise");
            dotsCreated = rig.FileCreated;
            dots = rig.CreatedBaseName;
        }
        using (Rig rig = NewRig(SectionFor(ParentDatabaseFile), ParentDatabaseFile))
        {
            Require(rig.Enabled && rig.Initialized, "the parent-reference sub-run did not initialise");
            parentCreated = rig.FileCreated;
            parent = rig.CreatedBaseName;
        }

        // The replayed arithmetic is cross-checked against the three files the pin
        // really created: its join has to name the file `Initialize` wrote, which
        // is what makes its directory column trustworthy for the two names that
        // create none and so leave nothing to check it against.
        Require(
            TrailingFilename == trailing,
            $"the replayed join for {TrailingDatabaseFile} answers {TrailingFilename}, the pin created {trailing}");
        Require(
            DotsFilename == dots,
            $"the replayed join for {DotsDatabaseFile} answers {DotsFilename}, the pin created {dots}");
        Require(
            ParentFilename == parent,
            $"the replayed join for {ParentDatabaseFile} answers {ParentFilename}, the pin created {parent}");

        lines.Scenario("file-name-split");
        lines.Value("trailing_file", TrailingDatabaseFile);
        lines.Flag("trailing_created", trailingCreated);
        lines.Value("trailing_basename", trailing);
        lines.Value("trailing_dirname", TrailingDirname);
        lines.Value("dots_file", DotsDatabaseFile);
        lines.Flag("dots_created", dotsCreated);
        lines.Value("dots_basename", dots);
        lines.Value("dots_dirname", DotsDirname);
        lines.Value("parent_file", ParentDatabaseFile);
        lines.Flag("parent_created", parentCreated);
        lines.Value("parent_basename", parent);

        // D251's pin-side column for all three divergences: the directory the join
        // at 151 uses, relative to the base directory, and the file name that join
        // produces. `parent_filename` is `parent_basename` read two ways, one off
        // the file the pin created and one off its own arithmetic, so the two
        // agreeing is a check on this helper and not a second opinion.
        lines.Value("parent_dirname", ParentDirname);
        lines.Value("parent_filename", ParentFilename);
        lines.Value("empty_dirname", EmptyDirname);
        lines.Value("empty_filename", EmptyFilename);
        lines.Value("trailingsep_file", TrailingSeparatorDatabaseFile);
        lines.Value("trailingsep_dirname", SeparatorDirname);
        lines.Value("trailingsep_filename", SeparatorFilename);
    }

    /// <summary>
    /// Scenario 7f: which file the pin's <c>Data Source={dbPath}</c> (172) really
    /// opens for the characters a configured <c>DatabaseFile</c> can carry, and
    /// whether persistence stays on for it.
    /// </summary>
    /// <remarks>
    /// The pin hands the joined path to System.Data.SQLite as a connection-string
    /// keyword value, so the answer here is the engine's and not this file's: for
    /// <c>?</c>, a valid <c>%</c> escape and <c>#</c> it opens the literal file
    /// the name says, and for a <c>;</c> that survives Nini's comment rule the
    /// parse throws, the catch at 162-166 logs it, sets <c>m_gridEnabled</c> false
    /// and leaves persistence off with no file. <c>configured</c> is the
    /// manager's own <c>m_databasePath</c>, so the recording says what Nini
    /// delivered rather than what this file expected, and the expectation is
    /// cross-checked against it at generation time.
    /// <para>
    /// <c>file_created</c> is a literal <c>File.Exists</c> over the path 147-152
    /// builds and not <c>Rig.FileCreated</c>, whose glob would treat the <c>?</c>
    /// in a search pattern as a one-character wildcard and could answer for a file
    /// the name does not say. <c>stray</c> counts the base directory's entries the
    /// run added beyond that file and its <c>-wal</c> and <c>-shm</c> pair, so a
    /// name that decoded into a subdirectory shows up as a stray and not as
    /// nothing at all. The three <c>log_*</c> columns are the pin's own two lines,
    /// 159-160 and the catch at 162-166, so the refusal is read off what the pin
    /// logged and not inferred from the fields; their text carries the region name
    /// and the absolute path, both runtime values, and is not recorded.
    /// </para>
    /// </remarks>
    static void ConnectString(Lines lines)
    {
        lines.Scenario("connect-string");
        foreach ((string label, string iniText, string configured) in ConnectCases)
        {
            string section =
                "[BotPersistence]\n    Enabled = true\n    DatabaseFile = " + iniText + "\n";
            string[] before = BaseDirectoryEntries();
            using Rig rig = NewRig(section, configured);
            string[] after = BaseDirectoryEntries();
            string basename = Path.GetFileName(ResolveDbPath(configured));
            string resolved = rig.ReadString("m_databasePath");
            Require(
                string.Equals(resolved, configured, StringComparison.Ordinal),
                $"Nini handed the manager {resolved ?? "<null>"} for the ini text {iniText}, not {configured}");
            lines.Value(label + "_ini_text", Escape(iniText));
            // The whole section this sub-run handed Nini, escaped the way the six
            // configuration scenarios escape theirs, so a consumer replays the
            // input the pin actually saw instead of rebuilding one that happens
            // to agree with it.
            lines.Value(label + "_section_text", Escape(section));
            lines.Value(label + "_configured", resolved);
            lines.Flag(label + "_enabled", rig.Enabled);
            lines.Flag(label + "_initialized", rig.Initialized);
            lines.Flag(label + "_file_created", File.Exists(ResolveDbPath(configured)));
            lines.Value(label + "_basename", basename);
            lines.Value(label + "_stray", StrayCount(before, after, basename));
            // The pin's own two log lines, so the verdict above is read off what
            // it logged and not inferred from the fields: 159-160 answers
            // "Initialized for region" and the catch at 162-166 answers
            // "Failed to initialize database". The messages carry the region name
            // and the absolute path, both runtime values, so only which of the two
            // ran is recorded and not their text.
            lines.Value(label + "_log_messages", rig.LogCount);
            lines.Flag(label + "_log_is_initialized", rig.LoggedInitialized);
            lines.Flag(label + "_log_is_initialize_failure", rig.LoggedInitializeFailure);
        }
    }

    /// <summary>The base directory's entry names, sorted ordinally.</summary>
    /// <remarks>
    /// Taken immediately before and after one <c>Initialize</c>, so the difference
    /// is that one run's and nothing else's. The names carry the region id, which
    /// is a literal of this tool, and no absolute path, which is a runtime value.
    /// </remarks>
    static string[] BaseDirectoryEntries()
    {
        List<string> names = new();
        foreach (string path in Directory.GetFileSystemEntries(AppDomain.CurrentDomain.BaseDirectory))
        {
            names.Add(Path.GetFileName(path));
        }

        names.Sort(StringComparer.Ordinal);
        return names.ToArray();
    }

    /// <summary>
    /// How many base directory entries the run added beyond one database file and
    /// its <c>-wal</c> and <c>-shm</c> pair.
    /// </summary>
    static int StrayCount(string[] before, string[] after, string basename)
    {
        HashSet<string> seen = new(before);
        HashSet<string> kept = new() { basename, basename + "-wal", basename + "-shm" };
        int stray = 0;
        foreach (string name in after)
        {
            if (!seen.Contains(name) && !kept.Contains(name))
            {
                stray++;
            }
        }

        return stray;
    }

    /// <summary>
    /// The pin's 147-152 lexical arithmetic over one configured name, on the
    /// runtime the pin runs on, returned as the two parts this fixture can hold
    /// without a runtime literal: the directory the join at 151 uses, expressed
    /// relative to the base directory, and the file name that join produces.
    /// </summary>
    /// <remarks>
    /// `Initialize` is not run for the two names that create no file, because both
    /// would make the pin write outside its own run directory. The four calls are
    /// the pin's own — `Path.Combine`, `Path.GetDirectoryName`,
    /// `Path.GetFileNameWithoutExtension` and `Path.GetExtension` — over the same
    /// inputs, which is what D251's divergence turns on: .NET's lexical rules
    /// against Rust's `Path` decomposition.
    /// </remarks>
    static (string Dirname, string Filename) PinPathParts(string databaseFile)
    {
        string baseDir = AppDomain.CurrentDomain.BaseDirectory;
        string dir = Path.GetDirectoryName(Path.Combine(baseDir, databaseFile)) ?? ".";
        string stem = Path.GetFileNameWithoutExtension(databaseFile);
        string ext = Path.GetExtension(databaseFile);
        string joined = Path.Combine(dir, $"{stem}_{RegionID}{ext}");
        return (RelativeToBase(baseDir, dir), Path.GetFileName(joined));
    }

    /// <summary>
    /// A directory expressed relative to the base directory: `.` for the base
    /// itself, `..` for anything above it, and the path below it otherwise. The
    /// base directory is a runtime path, so the fixture can hold neither it nor
    /// anything built from it.
    /// </summary>
    static string RelativeToBase(string baseDir, string dir)
    {
        char[] separators = new[] { Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar };
        string b = baseDir.TrimEnd(separators);
        string d = dir.TrimEnd(separators);
        if (d == b)
        {
            return ".";
        }

        if (d.StartsWith(b + Path.DirectorySeparatorChar, StringComparison.Ordinal))
        {
            return d.Substring(b.Length + 1);
        }

        return "..";
    }

    /// <summary>
    /// Seats one bot at an explicit position, rotation and pair of names and runs
    /// the pinned `SetPersistent` over it, so the row's value columns carry values
    /// this tool chose. The X the bot is placed at is an offset inside the parcel
    /// band the doubled land channel puts under it, because the pin resolves the
    /// parcel from the absolute X at 271-272 and answers NO_PERMISSION for a
    /// position no parcel covers.
    /// </summary>
    static int AddBotWith(
        Rig rig,
        int bot,
        int owner,
        int parcel,
        int ttlSeconds,
        string first,
        string last,
        float offsetX,
        float y,
        float z,
        Quaternion rotation)
    {
        UUID botID = BotId(bot);
        UUID ownerID = OwnerId(owner);
        StubParcel parcelSpec = rig.Land.Parcel(ParcelId(parcel), CreateObjectsFlag);
        ScenePresence presence = new()
        {
            AbsolutePosition = new Vector3(parcelSpec.MinX + offsetX, y, z),
            Rotation = rotation,
            Firstname = first,
            Lastname = last,
            ControllingClient = new StubClient(),
            Appearance = new AvatarAppearance { Marker = MarkerRow },
        };
        rig.Scene.AddPresence(botID, presence);
        rig.Bots.SetOwner(botID, ownerID);
        return rig.Manager.SetPersistent(botID, ownerID, ScriptId(bot), ObjectId(bot), ttlSeconds);
    }

    /// <summary>
    /// Every column of one row in `SELECT *` order, read through
    /// <c>IDataReader.GetName</c> so the column list comes from the table the pin
    /// created and not from a list this file keeps in step with it. A NULL reads
    /// as <see cref="NullText"/>.
    /// </summary>
    static (string[] Names, string[] Values) ReadRow(Rig rig, UUID botID)
    {
        using SQLiteConnection connection = OpenRead(rig.DbPath);
        using SQLiteCommand command = connection.CreateCommand();
        command.CommandText = "SELECT * FROM persistent_bots WHERE bot_id = @id";
        command.Parameters.AddWithValue("@id", botID.ToString());
        using SQLiteDataReader reader = command.ExecuteReader();
        if (!reader.Read())
            throw new InvalidOperationException($"bot {botID} has no row to read");
        int count = reader.FieldCount;
        string[] names = new string[count];
        string[] values = new string[count];
        for (int index = 0; index < count; index++)
        {
            names[index] = reader.GetName(index);
            values[index] = reader.IsDBNull(index) ? NullText : Text(reader.GetValue(index));
        }
        return (names, values);
    }

    /// <summary>The `[BotPersistence]` section text asking for one file name.</summary>
    static string SectionFor(string databaseFile) =>
        "[BotPersistence]\n    Enabled = true\n    DatabaseFile = " + databaseFile + "\n";

    /// <summary>The nine resolved configuration values, in the order 136-144 reads them.</summary>
    static void WriteNine(Lines lines, Rig rig)
    {
        lines.Value("database_file", rig.ReadString("m_databasePath"));
        lines.Value("max_per_parcel", rig.ReadInt("m_maxPerParcel"));
        lines.Value("max_per_owner", rig.ReadInt("m_maxPerOwner"));
        lines.Value("max_per_region", rig.ReadInt("m_maxPerRegion"));
        lines.Flag("separate_agent_pool", rig.ReadBool("m_separateAgentPool"));
        lines.Value("default_ttl", rig.ReadInt("m_defaultTTLSeconds"));
        lines.Value("position_save_interval", rig.ReadInt("m_positionSaveInterval"));
        lines.Value("cleanup_interval", rig.ReadInt("m_cleanupInterval"));
        lines.Value("respawn_rate", rig.ReadInt("m_respawnRate"));
    }

    /// <summary>
    /// Scenario 8: the schema of the file the pin created, dumped from SQLite
    /// itself rather than from the CREATE TABLE text at 186-221. Every column of
    /// `persistent_bots` in `PRAGMA table_info` order, then the table name and
    /// column count, the index count and each index's own `sqlite_master.sql`,
    /// then the journal mode the pin's `PRAGMA journal_mode=WAL` at 179 left in the
    /// file. `table_sql` is this tool's addition to the brief: a schema row whose
    /// fixture carried only the indexes could not be reviewed against the table
    /// they index.
    /// <para>
    /// Two counts in the real dump differ from the brief's, and both are recorded
    /// as measured: the table has 23 columns, not 22, and `sqlite_master` reports
    /// four indexes for it, not three — the three `CREATE INDEX` statements at
    /// 218-220 plus the implicit unique index `bot_id TEXT PRIMARY KEY` at 188
    /// makes, which carries a NULL `sql`. `explicit_index_count` and
    /// `implicit_autoindex_count` split the four so neither reading is lost.
    /// </para>
    /// </summary>
    static void SchemaColumns(Lines lines)
    {
        using Rig rig = NewRig(Defaults);
        Require(rig.Enabled && rig.FileCreated, "the schema scenario has no database to dump");

        List<Column> columns = new();
        List<Index> indexes = new();
        string tableSql;
        using (SQLiteConnection connection = OpenRead(rig.DbPath))
        {
            using (SQLiteCommand command = connection.CreateCommand())
            {
                command.CommandText = "PRAGMA table_info(persistent_bots);";
                using SQLiteDataReader reader = command.ExecuteReader();
                while (reader.Read())
                {
                    columns.Add(new Column
                    {
                        Name = Text(reader.GetValue(1)),
                        Type = Text(reader.GetValue(2)),
                        NotNull = Number(reader.GetValue(3)),
                        Default = DefaultText(reader.GetValue(4)),
                        PrimaryKey = Number(reader.GetValue(5)),
                    });
                }
            }

            using (SQLiteCommand command = connection.CreateCommand())
            {
                command.CommandText =
                    "SELECT name, sql FROM sqlite_master WHERE type = 'index' "
                    + "AND tbl_name = 'persistent_bots' ORDER BY name;";
                using SQLiteDataReader reader = command.ExecuteReader();
                while (reader.Read())
                {
                    object sql = reader.GetValue(1);
                    indexes.Add(new Index
                    {
                        Name = Text(reader.GetValue(0)),
                        SqlIsNull = sql == null || sql is DBNull,
                        Sql = sql == null || sql is DBNull ? "" : Text(sql),
                    });
                }
            }

            using (SQLiteCommand command = connection.CreateCommand())
            {
                command.CommandText =
                    "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'persistent_bots';";
                object value = command.ExecuteScalar();
                tableSql = value == null || value is DBNull ? "" : Text(value);
            }
        }

        Require(columns.Count > 0, "PRAGMA table_info answered no columns for persistent_bots");
        lines.Scenario("schema-columns");
        foreach (Column column in columns)
        {
            lines.Raw($"column_{column.Name} {column.Type} {column.NotNull} {column.Default} {column.PrimaryKey}");
        }

        lines.Value("table_name", "persistent_bots");
        lines.Value("column_count", columns.Count);
        lines.Value("index_count", indexes.Count);
        int explicitIndexes = 0;
        int implicitIndexes = 0;
        foreach (Index index in indexes)
        {
            if (index.SqlIsNull)
                implicitIndexes++;
            else
                explicitIndexes++;
            lines.Value($"index_{index.Name}", index.SqlIsNull ? "none" : Escape(index.Sql));
        }

        // The brief asked for `index_count 3`, the three `CREATE INDEX` statements
        // at BotPersistenceManager.cs 218-220. SQLite reports four: `bot_id TEXT
        // PRIMARY KEY` at 188 makes an implicit unique index whose `sql` column is
        // NULL, and that index is what lets the pin's `INSERT OR REPLACE` at 324
        // replace on the key. Both counts are recorded so neither reading is lost.
        lines.Value("explicit_index_count", explicitIndexes);
        lines.Value("implicit_autoindex_count", implicitIndexes);
        lines.Value("journal_mode", rig.JournalMode());
        lines.Value("table_sql", Escape(tableSql));
    }

    /// <summary>
    /// Scenario 9: the three caps at their field defaults — 10 per parcel, 15 per
    /// owner, 50 per region (87-89) — each reached on its own so no cap masks
    /// another, then the order case. Every row below is inserted by the real
    /// `SetPersistent`; the four sub-runs are:
    ///
    ///   parcel — owner 1, one parcel (parcel 1), bots 1-11 all placed inside it.
    ///     Calls 1-10 return 0; call 11, made with 10 active rows, returns -3.
    ///     The region holds 10 of its 50 and the owner 10 of its 15, so neither
    ///     other cap can be what refused.
    ///   owner — owner 2, two parcels alternating (parcels 2 and 3), bots 1-16.
    ///     Calls 1-15 return 0; call 16, made with 15 active rows for owner 2,
    ///     returns -4. The region holds 15 of its 50 and the two parcels hold 8
    ///     and 7 of their 10.
    ///   region — bots 1-51, each with its own owner and its own parcel, then bot
    ///     51 with a 51st owner and parcel. Calls 1-50 return 0; call 51, made
    ///     with 50 active rows in the region, returns -5. No owner holds more than
    ///     one row and no parcel more than one.
    ///   order — owner 9 takes bots 1-15 over parcels 2 and 3 (8 and 7 rows), then
    ///     35 bots with 35 distinct owners and 35 distinct parcels bring the region
    ///     to 50, then bot 51 owned by owner 9 on a fresh parcel. Both the region
    ///     count (50) and owner 9's count (15) stand at their caps when that call
    ///     runs, so an answer of -5 rather than -4 is the region test at 606-613
    ///     firing before the owner test at 616-626; no other order can produce it.
    /// </summary>
    static void CapsDefaults(Lines lines)
    {
        int regionLimit = 0;
        int ownerLimit = 0;
        int parcelLimit = 0;

        int[] parcelCodes = new int[11];
        using (Rig parcel = NewRig(Defaults))
        {
            for (int bot = 1; bot <= 11; bot++)
                parcelCodes[bot - 1] = AddBot(parcel, bot, 1, 1, 600);
            Require(parcel.CountRegion(RegionID.ToString()) == 10, "the parcel sub-run did not leave 10 rows");
            Require(parcelCodes[10] == BotPersistError.PARCEL_CAP, "the parcel cap did not refuse the 11th bot");
        }

        int[] ownerCodes = new int[16];
        using (Rig owner = NewRig(Defaults))
        {
            for (int bot = 1; bot <= 16; bot++)
                ownerCodes[bot - 1] = AddBot(owner, bot, 2, bot % 2 == 1 ? 2 : 3, 600);
            Require(owner.CountOwner(OwnerId(2), RegionID.ToString()) == 15, "the owner sub-run did not leave 15 rows");
            Require(ownerCodes[15] == BotPersistError.OWNER_CAP, "the owner cap did not refuse the 16th bot");
        }

        int[] regionCodes = new int[51];
        using (Rig region = NewRig(Defaults))
        {
            for (int bot = 1; bot <= 51; bot++)
                regionCodes[bot - 1] = AddBot(region, bot, bot, bot, 600);
            Require(region.CountRegion(RegionID.ToString()) == 50, "the region sub-run did not leave 50 rows");
            Require(regionCodes[50] == BotPersistError.REGION_CAP, "the region cap did not refuse the 51st bot");
            regionLimit = region.ReadInt("m_maxPerRegion");
            ownerLimit = region.ReadInt("m_maxPerOwner");
            parcelLimit = region.ReadInt("m_maxPerParcel");
        }

        long orderRegionRows;
        long orderOwnerRows;
        int orderCode;
        using (Rig order = NewRig(Defaults))
        {
            for (int bot = 1; bot <= 15; bot++)
                AddBot(order, bot, 9, bot % 2 == 1 ? 2 : 3, 600);
            for (int step = 0; step < 35; step++)
                AddBot(order, 16 + step, 20 + step, 20 + step, 600);
            orderRegionRows = order.CountRegion(RegionID.ToString());
            orderOwnerRows = order.CountOwner(OwnerId(9), RegionID.ToString());
            orderCode = AddBot(order, 51, 9, 60, 600);
            Require(orderRegionRows == 50 && orderOwnerRows == 15, "the order sub-run did not reach both caps");
        }

        lines.Scenario("caps-defaults");
        lines.Value("region_limit", regionLimit);
        lines.Value("owner_limit", ownerLimit);
        lines.Value("parcel_limit", parcelLimit);
        lines.Flag("parcel_admitted_at_9_existing", parcelCodes[9] == 0);
        lines.Flag("parcel_refused_at_10_existing", parcelCodes[10] == BotPersistError.PARCEL_CAP);
        lines.Value("parcel_refusal_code", parcelCodes[10]);
        lines.Flag("owner_admitted_at_14_existing", ownerCodes[13] == 0);
        lines.Flag("owner_refused_at_15_existing", ownerCodes[15] == BotPersistError.OWNER_CAP);
        lines.Value("owner_refusal_code", ownerCodes[15]);
        lines.Flag("region_admitted_at_49_existing", regionCodes[49] == 0);
        lines.Flag("region_refused_at_50_existing", regionCodes[50] == BotPersistError.REGION_CAP);
        lines.Value("region_refusal_code", regionCodes[50]);
        lines.Value("order_region_rows", orderRegionRows);
        lines.Value("order_owner_rows", orderOwnerRows);
        lines.Value("order_code", orderCode);
        lines.Flag("order_is_region_cap", orderCode == BotPersistError.REGION_CAP);
        lines.Flag("order_is_owner_cap", orderCode == BotPersistError.OWNER_CAP);
    }

    /// <summary>
    /// Scenario 10: the same three boundaries with the caps configured to 2, which
    /// is what shows the enforcement reads the configuration rather than carrying
    /// the field initials. Each sub-run configures one cap and leaves the other two
    /// at their defaults, because with all three at 2 the region test at 606-613
    /// fires first and the owner and parcel boundaries could not be observed at
    /// all — the 3rd bot would answer -5 three times over.
    /// </summary>
    static void CapsConfigured(Lines lines)
    {
        bool readBack = true;

        int[] regionCodes = new int[3];
        using (Rig region = NewRig(Cap("MaxPerRegion", 2)))
        {
            for (int bot = 1; bot <= 3; bot++)
                regionCodes[bot - 1] = AddBot(region, bot, 1, bot, 600);
            readBack &= region.ReadInt("m_maxPerRegion") == 2
                && region.ReadInt("m_maxPerOwner") == 15
                && region.ReadInt("m_maxPerParcel") == 10;
            Require(region.CountRegion(RegionID.ToString()) == 2, "the configured region cap did not hold at 2");
            Require(regionCodes[2] == BotPersistError.REGION_CAP, "the configured region cap did not refuse the 3rd bot");
        }

        int[] ownerCodes = new int[3];
        using (Rig owner = NewRig(Cap("MaxPerOwner", 2)))
        {
            for (int bot = 1; bot <= 3; bot++)
                ownerCodes[bot - 1] = AddBot(owner, bot, 1, bot % 2 == 1 ? 2 : 3, 600);
            readBack &= owner.ReadInt("m_maxPerOwner") == 2
                && owner.ReadInt("m_maxPerRegion") == 50
                && owner.ReadInt("m_maxPerParcel") == 10;
            Require(owner.CountOwner(OwnerId(1), RegionID.ToString()) == 2, "the configured owner cap did not hold at 2");
            Require(ownerCodes[2] == BotPersistError.OWNER_CAP, "the configured owner cap did not refuse the 3rd bot");
        }

        int[] parcelCodes = new int[3];
        using (Rig parcel = NewRig(Cap("MaxPerParcel", 2)))
        {
            for (int bot = 1; bot <= 3; bot++)
                parcelCodes[bot - 1] = AddBot(parcel, bot, 1, 1, 600);
            readBack &= parcel.ReadInt("m_maxPerParcel") == 2
                && parcel.ReadInt("m_maxPerRegion") == 50
                && parcel.ReadInt("m_maxPerOwner") == 15;
            Require(parcel.CountParcel(ParcelId(1).ToString()) == 2, "the configured parcel cap did not hold at 2");
            Require(parcelCodes[2] == BotPersistError.PARCEL_CAP, "the configured parcel cap did not refuse the 3rd bot");
        }

        lines.Scenario("caps-configured");
        lines.Value("configured_region_limit", 2);
        lines.Flag("configured_region_admitted_at_1_existing", regionCodes[1] == 0);
        lines.Flag("configured_region_refused_at_2_existing", regionCodes[2] == BotPersistError.REGION_CAP);
        lines.Value("configured_region_refusal_code", regionCodes[2]);
        lines.Value("configured_owner_limit", 2);
        lines.Flag("configured_owner_admitted_at_1_existing", ownerCodes[1] == 0);
        lines.Flag("configured_owner_refused_at_2_existing", ownerCodes[2] == BotPersistError.OWNER_CAP);
        lines.Value("configured_owner_refusal_code", ownerCodes[2]);
        lines.Value("configured_parcel_limit", 2);
        lines.Flag("configured_parcel_admitted_at_1_existing", parcelCodes[1] == 0);
        lines.Flag("configured_parcel_refused_at_2_existing", parcelCodes[2] == BotPersistError.PARCEL_CAP);
        lines.Value("configured_parcel_refusal_code", parcelCodes[2]);
        lines.Flag("configured_values_read_back", readBack);
    }

    /// <summary>
    /// Scenario 11: the TTL arithmetic at 288-292. `effectiveTTL` is
    /// `ttlSeconds > 0 ? ttlSeconds : m_defaultTTLSeconds`, and the expiry column
    /// is written only when that is greater than zero, so a zero or a negative
    /// argument falls back to the configured default and a default of zero stores
    /// NULL. The heartbeat at 528-555 then re-derives the expiry from the default
    /// alone, ignoring the TTL the original call was given.
    ///
    /// Rows inserted: the default sub-run takes bots 1-3 under owners 1-3 with 0,
    /// -5 and 120 seconds and heartbeats bot 3; the `DefaultTTL = 0` sub-run takes
    /// bot 4 under owner 4 with 0 seconds and heartbeats it too; the round-trip
    /// sub-run takes bot 5 under owner 5 with 300 seconds.
    /// <para>
    /// `same_row_keeps_created_and_updated` is the nullity half of the zero-TTL
    /// case and is a different measurement from the line above it: bot 4's row
    /// holds both NOT NULL timestamp columns while its expiry is NULL, so the
    /// INSERT ran and stored the row and only the expiry is absent.
    /// </para>
    /// </summary>
    static void Ttl(Lines lines)
    {
        long defaultSeconds;
        long zeroDiff;
        long negativeDiff;
        long positiveDiff;
        long heartbeatDiff;
        bool heartbeatRewrote;
        bool heartbeatAdvancedUpdated;

        using (Rig rig = NewRig(Defaults))
        {
            Require(rig.Enabled && rig.Initialized, "the TTL sub-run did not initialise the manager");
            defaultSeconds = rig.ReadInt("m_defaultTTLSeconds");
            AddBot(rig, 1, 1, 1, 0);
            AddBot(rig, 2, 2, 1, -5);
            AddBot(rig, 3, 3, 1, 120);

            Times first = ReadTimes(rig, BotId(1));
            Times second = ReadTimes(rig, BotId(2));
            Times third = ReadTimes(rig, BotId(3));
            zeroDiff = DiffTicks(first);
            negativeDiff = DiffTicks(second);
            positiveDiff = DiffTicks(third);

            rig.Manager.TouchHeartbeat(BotId(3));
            Times touched = ReadTimes(rig, BotId(3));
            heartbeatRewrote = Parse(touched.Expires) > Parse(third.Expires);
            heartbeatAdvancedUpdated = Parse(touched.Updated) > Parse(third.Updated);
            heartbeatDiff = DiffTicks(touched);
        }

        bool defaultZeroStoresNull;
        bool zeroRowKeepsTheOtherTwo;
        bool heartbeatWithZeroKeepsNull;
        using (Rig rig = NewRig(ZeroTtl))
        {
            Require(rig.ReadInt("m_defaultTTLSeconds") == 0, "the zero-TTL sub-run did not read DefaultTTL = 0");
            AddBot(rig, 4, 4, 1, 0);
            Times zeroRow = ReadTimes(rig, BotId(4));
            defaultZeroStoresNull = zeroRow.ExpiresIsNull;
            zeroRowKeepsTheOtherTwo = !zeroRow.CreatedIsNull && !zeroRow.UpdatedIsNull;
            rig.Manager.TouchHeartbeat(BotId(4));
            heartbeatWithZeroKeepsNull = ReadTimes(rig, BotId(4)).ExpiresIsNull;
        }

        bool roundTrips;
        using (Rig rig = NewRig(Defaults))
        {
            AddBot(rig, 5, 5, 1, 300);
            Times row = ReadTimes(rig, BotId(5));
            roundTrips = RoundTrips(row.Created) && RoundTrips(row.Updated) && RoundTrips(row.Expires);
        }

        lines.Scenario("ttl");
        lines.Flag("ttl_zero_falls_back_to_default", zeroDiff == defaultSeconds * TicksPerSecond);
        lines.Flag("ttl_negative_falls_back_to_default", negativeDiff == defaultSeconds * TicksPerSecond);
        lines.Flag("ttl_positive_used_as_given", positiveDiff == 120 * TicksPerSecond);
        lines.Flag("heartbeat_rewrites_expiry", heartbeatRewrote);
        lines.Flag(
            "heartbeat_expiry_is_touch_plus_default_ttl",
            Math.Abs(heartbeatDiff / (double)TicksPerSecond - defaultSeconds) <= HeartbeatToleranceSeconds);
        lines.Flag(
            "heartbeat_ignores_the_call_ttl",
            Math.Abs(heartbeatDiff / (double)TicksPerSecond - 120.0) > HeartbeatToleranceSeconds);
        lines.Flag("heartbeat_advances_updated_at", heartbeatAdvancedUpdated);
        lines.Flag("default_ttl_zero_with_zero_seconds_stores_null", defaultZeroStoresNull);
        lines.Flag("same_row_keeps_created_and_updated", zeroRowKeepsTheOtherTwo);
        lines.Flag("heartbeat_with_default_ttl_zero_keeps_null", heartbeatWithZeroKeepsNull);
        lines.Flag("timestamp_format_round_trips", roundTrips);
    }

    /// <summary>
    /// Scenario 12: `appearance_data` is the bot's own look (294-310, 353-354).
    /// The stored bytes of bot 1 must be the map its own presence packed — valid
    /// UTF-8, parseable by the pin's own `OSDParser.DeserializeLLSDXml`, carrying
    /// that bot's marker and neither the other bot's nor the owner's — and the two
    /// ways the pack produces nothing must store SQL NULL: a presence whose
    /// `Appearance` is null never enters the block at 296, and a `Pack` that throws
    /// is caught at 305-309, logs a warning and leaves the call succeeding.
    ///
    /// Rows inserted: bots 1-4 under owner 1 on parcel 1. Bot 1 packs
    /// <c>MarkerAlfa</c>, bot 2 <c>MarkerBeta</c>, bot 3 has no appearance at all
    /// and bot 4's appearance refuses to pack. Owner 1 is also seated in the scene
    /// under its own id carrying <c>MarkerOwner</c>, so a stored owner's look could
    /// not pass for a stored bot's; the owner is never persisted and has no row.
    /// </summary>
    static void AppearanceData(Lines lines)
    {
        using Rig rig = NewRig(Defaults);
        Require(rig.Enabled && rig.Initialized, "the appearance sub-run did not initialise the manager");
        SeatOwner(rig, OwnerId(1), MarkerOwner);

        AddBot(rig, 1, 1, 1, 600, MarkerAlfa);
        AddBot(rig, 2, 1, 1, 600, MarkerBeta);
        AddBot(rig, 3, 1, 1, 600, nullAppearance: true);
        LoggerProvider.Clear();
        int throwingCode = AddBot(rig, 4, 1, 1, 600, throwOnPack: true);

        byte[] alfa = ReadAppearance(rig, BotId(1));
        byte[] beta = ReadAppearance(rig, BotId(2));
        byte[] none = ReadAppearance(rig, BotId(3));
        byte[] threw = ReadAppearance(rig, BotId(4));

        string alfaText = alfa == null ? null : DecodeUtf8(alfa);
        string betaText = beta == null ? null : DecodeUtf8(beta);
        bool parses = false;
        bool parsesToMap = false;
        if (alfaText != null)
        {
            try
            {
                OSD osd = OSDParser.DeserializeLLSDXml(alfaText);
                parses = true;
                parsesToMap = osd is OSDMap;
            }
            catch (Exception)
            {
                parses = false;
            }
        }

        int warnings = 0;
        foreach (string message in LoggerProvider.Messages())
        {
            if (message.StartsWith("warning ", StringComparison.Ordinal))
                warnings++;
        }

        lines.Scenario("appearance-data");
        lines.Flag("appearance_column_non_null", alfa != null);
        lines.Flag("appearance_is_valid_utf8", alfaText != null);
        lines.Flag("appearance_parses_as_llsd_xml", parses);
        lines.Flag("appearance_parses_to_an_osd_map", parsesToMap);
        lines.Flag("appearance_carries_its_own_marker", alfaText != null && alfaText.Contains(MarkerAlfa, StringComparison.Ordinal));
        lines.Flag("appearance_carries_not_the_other_bot_marker", alfaText != null && !alfaText.Contains(MarkerBeta, StringComparison.Ordinal));
        lines.Flag("appearance_carries_not_the_owner_marker", alfaText != null && !alfaText.Contains(MarkerOwner, StringComparison.Ordinal));
        lines.Flag("other_bot_stores_its_own_marker", betaText != null && betaText.Contains(MarkerBeta, StringComparison.Ordinal));
        lines.Flag("null_appearance_stores_sql_null", none == null);
        lines.Flag("throwing_pack_stores_sql_null", threw == null);
        lines.Flag("throwing_pack_returns_ok", throwingCode == 0);
        lines.Flag("throwing_pack_logs_warning", warnings == 1);
        lines.Value("throwing_pack_warning_count", warnings);
    }

    // --- the rig -------------------------------------------------------------

    static string Cap(string key, int value) =>
        "[BotPersistence]\n    Enabled = true\n    " + key + " = "
        + value.ToString(CultureInfo.InvariantCulture) + "\n";

    /// <summary>
    /// A fresh manager over a fresh doubled world, with the database file the pin
    /// is about to create removed first so `file_created` means what it says.
    /// </summary>
    // --- Q633 (P5.45b): cleanup, position save, the admin controls and the
    // respawn plan. These four drive the pinned RunCleanup (778-853),
    // SaveAllPositions (684-764), ListActiveBots (1287-1330),
    // ClearAllPersistentBots (1212-1240), ClearOwnerPersistentBots (1245-1282),
    // DeactivateRecord (1184-1207), MarkAppearanceDirty (560-565) and
    // LoadPersistentBots (903-1016) over the doubles, and read the rows back with
    // a second connection. Nothing here reimplements the manager. ─────────────

    /// <summary>
    /// Scenario 18: the pinned <c>RunCleanup</c> (778-853). One row expires on the
    /// text comparison at 792-797, one is left standing because its creator object
    /// still exists (817-819), one is orphaned because its creator is gone, and one
    /// is left standing because its creator column does not parse and the
    /// <c>UUID.TryParse</c> at 814 skips it. The expired row is taken inactive
    /// before the orphan SELECT runs (914 calls cleanup first inside the load, but
    /// this scenario calls cleanup directly), so it is not in the orphan sweep's
    /// <c>active = 1</c> set.
    /// <para>
    /// Rows inserted: bots 1-4 under owner 1 on parcel 1. Bot 1's expiry is a day
    /// in the past, bot 2's a day in the future, bot 3's is set to SQL NULL, and
    /// bot 4's creator column is overwritten with text that is not a UUID. Only
    /// bot 2's creator object is told to exist, so bot 3 — active, unexpired and
    /// with a gone creator — is the one the sweep orphans.
    /// </para>
    /// </summary>
    static void CleanupPass(Lines lines)
    {
        long active1 = -1;
        string reason1 = "";
        long active2 = -1;
        string reason2 = "";
        long active3 = -1;
        string reason3 = "";
        long active4 = -1;
        string reason4 = "";
        long expiredRows;
        long orphanedRows;
        using (Rig rig = NewRig(Defaults))
        {
            Require(rig.Enabled && rig.Initialized, "the cleanup sub-run did not initialise the manager");
            Require(AddBot(rig, 1, 1, 1, 600) == BotPersistError.OK, "cleanup bot 1 was not persisted");
            Require(AddBot(rig, 2, 1, 1, 600) == BotPersistError.OK, "cleanup bot 2 was not persisted");
            Require(AddBot(rig, 3, 1, 1, 600) == BotPersistError.OK, "cleanup bot 3 was not persisted");
            Require(AddBot(rig, 4, 1, 1, 600) == BotPersistError.OK, "cleanup bot 4 was not persisted");

            // Bot 1 expires yesterday, bot 2 tomorrow, bot 3 never.
            WriteColumn(rig, BotId(1), "expires_at", DateTime.UtcNow.AddDays(-1).ToString("o", CultureInfo.InvariantCulture));
            WriteColumn(rig, BotId(2), "expires_at", DateTime.UtcNow.AddDays(1).ToString("o", CultureInfo.InvariantCulture));
            WriteColumn(rig, BotId(3), "expires_at", DBNull.Value);
            // Bot 4's creator column is not a UUID, so 814 skips it.
            WriteColumn(rig, BotId(4), "creator_object", "not-a-uuid");

            // Bot 2's creator object still exists, so its row stands. Bot 3's is
            // gone, so the sweep orphans it; bot 1 was already taken expired and
            // is not in the active set the sweep reads, and bot 4's creator does
            // not parse so 814 skips it.
            rig.Scene.AddPart(ObjectId(2));

            // RunCleanup (778) is void; the observable is the rows it left.
            rig.Manager.RunCleanup();
            (active1, reason1) = ReadRowState(rig, BotId(1));
            (active2, reason2) = ReadRowState(rig, BotId(2));
            (active3, reason3) = ReadRowState(rig, BotId(3));
            (active4, reason4) = ReadRowState(rig, BotId(4));
            expiredRows = CountReason(rig, "expired");
            orphanedRows = CountReason(rig, "orphaned");
        }

        lines.Scenario("cleanup-pass");
        lines.Value("expired_rows", expiredRows);
        lines.Value("orphaned_rows", orphanedRows);
        lines.Value("bot1_active", active1);
        lines.Value("bot1_reason", reason1);
        lines.Value("bot2_active", active2);
        lines.Value("bot2_reason", reason2);
        lines.Value("bot3_active", active3);
        lines.Value("bot3_reason", reason3);
        lines.Value("bot4_active", active4);
        lines.Value("bot4_reason", reason4);
    }

    /// <summary>How many rows carry one <c>deactivation_reason</c>.</summary>
    static long CountReason(Rig rig, string reason)
    {
        using SQLiteConnection connection = OpenRead(rig.DbPath);
        using SQLiteCommand command = connection.CreateCommand();
        command.CommandText =
            "SELECT COUNT(*) FROM persistent_bots WHERE deactivation_reason = @reason";
        command.Parameters.AddWithValue("@reason", reason);
        return Convert.ToInt64(command.ExecuteScalar(), CultureInfo.InvariantCulture);
    }

    /// <summary>
    /// Scenario 19: the pinned <c>SaveAllPositions</c> (684-764). Both bots move;
    /// only the one marked dirty by <c>MarkAppearanceDirty</c> (560-565) has its
    /// appearance column rewritten (710-731), and the dirty set is cleared by the
    /// save (692-697) so a second save leaves it alone. The position and rotation
    /// are written for both (743-752).
    /// <para>
    /// Rows inserted: bots 1 and 2 under owner 1 on parcel 1, each seated with a
    /// look of its own. Both presences then move and change their look marker; bot
    /// 1 is marked dirty and bot 2 is not.
    /// </para>
    /// </summary>
    static void SavePositionsPass(Lines lines)
    {
        string bot1Marker;
        string bot2Marker;
        string bot1Position;
        string bot2Position;
        bool bot1Rotated;
        using (Rig rig = NewRig(Defaults))
        {
            Require(rig.Enabled && rig.Initialized, "the position-save sub-run did not initialise the manager");
            Require(AddBot(rig, 1, 1, 1, 600, MarkerAlfa) == BotPersistError.OK, "save bot 1 was not persisted");
            Require(AddBot(rig, 2, 1, 1, 600, MarkerBeta) == BotPersistError.OK, "save bot 2 was not persisted");

            // Move both presences and change both looks.
            ScenePresence first = rig.Scene.GetScenePresence(BotId(1));
            first.AbsolutePosition = new Vector3(111.5f, 222.25f, 33.75f);
            first.Rotation = new Quaternion(0.5f, 0.25f, 0.125f, 0.0625f);
            first.Appearance = new AvatarAppearance { Marker = "q633-first-new" };
            ScenePresence second = rig.Scene.GetScenePresence(BotId(2));
            second.AbsolutePosition = new Vector3(44.5f, 55.25f, 66.5f);
            second.Appearance = new AvatarAppearance { Marker = "q633-second-new" };

            // Only bot 1 is dirty.
            rig.Manager.MarkAppearanceDirty(BotId(1));

            // SaveAllPositions (684) is void; the observable is the rows it left.
            rig.Manager.SaveAllPositions();

            bot1Marker = DecodeUtf8(ReadAppearance(rig, BotId(1)) ?? Array.Empty<byte>());
            bot2Marker = DecodeUtf8(ReadAppearance(rig, BotId(2)) ?? Array.Empty<byte>());
            bot1Position = ReadPosition(rig, BotId(1));
            bot2Position = ReadPosition(rig, BotId(2));
            bot1Rotated = ReadRotation(rig, BotId(1)) == "0.5,0.25,0.125,0.0625";
        }

        lines.Scenario("save-positions");
        lines.Value("bot1_position", bot1Position);
        lines.Value("bot2_position", bot2Position);
        lines.Flag("bot1_carries_new_look", bot1Marker.Contains("q633-first-new", StringComparison.Ordinal));
        lines.Flag("bot1_dropped_old_look", !bot1Marker.Contains(MarkerAlfa, StringComparison.Ordinal));
        lines.Flag("bot2_keeps_old_look", bot2Marker.Contains(MarkerBeta, StringComparison.Ordinal));
        lines.Flag("bot2_did_not_write_new_look", !bot2Marker.Contains("q633-second-new", StringComparison.Ordinal));
        lines.Flag("bot1_rotation_written", bot1Rotated);
    }

    /// <summary>The row's four rotation components as the pin stored them.</summary>
    static string ReadRotation(Rig rig, UUID botID)
    {
        using SQLiteConnection connection = OpenRead(rig.DbPath);
        using SQLiteCommand command = connection.CreateCommand();
        command.CommandText =
            "SELECT rotation_x, rotation_y, rotation_z, rotation_w FROM persistent_bots WHERE bot_id = @id";
        command.Parameters.AddWithValue("@id", botID.ToString());
        using SQLiteDataReader reader = command.ExecuteReader();
        if (!reader.Read())
            throw new InvalidOperationException($"bot {botID} has no row to read");
        return string.Join(
            ",",
            Convert.ToDouble(reader.GetValue(0), CultureInfo.InvariantCulture).ToString("0.####", CultureInfo.InvariantCulture),
            Convert.ToDouble(reader.GetValue(1), CultureInfo.InvariantCulture).ToString("0.####", CultureInfo.InvariantCulture),
            Convert.ToDouble(reader.GetValue(2), CultureInfo.InvariantCulture).ToString("0.####", CultureInfo.InvariantCulture),
            Convert.ToDouble(reader.GetValue(3), CultureInfo.InvariantCulture).ToString("0.####", CultureInfo.InvariantCulture));
    }

    /// <summary>
    /// Scenario 20: the three admin controls the console commands reach. Two bots
    /// under two owners are listed in <c>created_at ASC</c> order (1301), then
    /// <c>ClearOwnerPersistentBots</c> (1245-1282) takes the first owner's rows and
    /// <c>ClearAllPersistentBots</c> (1212-1240) takes the rest. Each row's
    /// <c>deactivation_reason</c> is the literal its UPDATE writes
    /// (<c>admin_clear_owner</c> at 1254, <c>admin_clear</c> at 1221), which is
    /// what tells the two clears apart.
    /// <para>
    /// Rows inserted: bot 1 under owner 1 and bot 2 under owner 2, both on parcel
    /// 1, with bot 1's <c>created_at</c> set before bot 2's.
    /// </para>
    /// </summary>
    static void ListClearPass(Lines lines)
    {
        int listed;
        string firstListed;
        string secondListed;
        string firstOwner;
        int ownerCleared;
        long bot1AfterOwner;
        string bot1ReasonAfterOwner;
        long bot2AfterOwner;
        int allCleared;
        long bot2AfterAll;
        string bot2ReasonAfterAll;
        using (Rig rig = NewRig(Defaults))
        {
            Require(rig.Enabled && rig.Initialized, "the admin sub-run did not initialise the manager");
            Require(AddBot(rig, 1, 1, 1, 600) == BotPersistError.OK, "admin bot 1 was not persisted");
            Require(AddBot(rig, 2, 2, 1, 600) == BotPersistError.OK, "admin bot 2 was not persisted");
            // Bot 2 carries the earlier created_at, so the pin's `created_at ASC`
            // list answers bot 2 first and the recorded order is distinguishable
            // from a bot_id order; a Ferroan list that ordered by bot_id would
            // answer bot 1 first and fail against these recorded values.
            WriteColumn(rig, BotId(1), "created_at", "2026-01-02T00:00:00.0000000Z");
            WriteColumn(rig, BotId(2), "created_at", "2026-01-01T00:00:00.0000000Z");

            var listedBots = rig.Manager.ListActiveBots();
            listed = listedBots.Count;
            firstListed = listedBots.Count > 0 ? listedBots[0].BotID.ToString() : "<short>";
            secondListed = listedBots.Count > 1 ? listedBots[1].BotID.ToString() : "<short>";
            firstOwner = listedBots.Count > 0 ? listedBots[0].OwnerID.ToString() : "<short>";

            ownerCleared = rig.Manager.ClearOwnerPersistentBots(OwnerId(1));
            (bot1AfterOwner, bot1ReasonAfterOwner) = ReadRowState(rig, BotId(1));
            (bot2AfterOwner, _) = ReadRowState(rig, BotId(2));

            allCleared = rig.Manager.ClearAllPersistentBots();
            (bot2AfterAll, bot2ReasonAfterAll) = ReadRowState(rig, BotId(2));
        }

        lines.Scenario("list-clear");
        lines.Value("listed", listed);
        lines.Value("first_listed", firstListed);
        lines.Value("second_listed", secondListed);
        lines.Value("first_listed_owner", firstOwner);
        lines.Value("owner_cleared", ownerCleared);
        lines.Value("bot1_active_after_owner_clear", bot1AfterOwner);
        lines.Value("bot1_reason_after_owner_clear", bot1ReasonAfterOwner);
        lines.Value("bot2_active_after_owner_clear", bot2AfterOwner);
        lines.Value("all_cleared", allCleared);
        lines.Value("bot2_active_after_all_clear", bot2AfterAll);
        lines.Value("bot2_reason_after_all_clear", bot2ReasonAfterAll);
    }

    /// <summary>
    /// Scenario 21: the pinned <c>LoadPersistentBots</c> (903-1016). Three valid
    /// bots are queued in the SELECT's <c>created_at ASC</c> order (931) and the
    /// respawn timer runs at <c>1000 / RespawnRate</c> ms (1011); a fourth whose
    /// position is under no parcel is refused <c>parcel_not_found</c> (1028-1029)
    /// and deactivated. The respawn timer is stopped as soon as the load answers so
    /// the queue is read before a tick can spawn it.
    /// <para>
    /// Rows inserted: bots 1-3 under owner 1 on parcel 1 with increasing
    /// <c>created_at</c>, and bot 4 moved to an X no parcel band covers. Every
    /// creator object is told to exist so the cleanup the load runs first (914)
    /// orphans nothing and the validation is what refuses bot 4.
    /// </para>
    /// </summary>
    static void RespawnPass(Lines lines)
    {
        string order;
        int queued;
        string interval;
        string badOrder;
        long bot4Active;
        string bot4Reason;
        string badInterval;
        long bot1ActiveAfter;
        using (Rig rig = NewRig(Defaults))
        {
            Require(rig.Enabled && rig.Initialized, "the respawn sub-run did not initialise the manager");
            for (int index = 1; index <= 3; index++)
            {
                Require(AddBot(rig, index, 1, 1, 600) == BotPersistError.OK, $"respawn bot {index} was not persisted");
                rig.Scene.AddPart(ObjectId(index));
            }
            WriteColumn(rig, BotId(1), "created_at", "2026-02-01T00:00:00.0000000Z");
            WriteColumn(rig, BotId(2), "created_at", "2026-02-02T00:00:00.0000000Z");
            WriteColumn(rig, BotId(3), "created_at", "2026-02-03T00:00:00.0000000Z");

            // LoadPersistentBots (903) is void; the queue and the timer it started
            // are the observables. The timer is stopped before a tick can spawn.
            rig.Manager.LoadPersistentBots();
            StopRespawnTimer(rig.Manager);
            order = ReadRespawnQueueOrder(rig.Manager);
            queued = order == "<none>" || order.Length == 0 ? 0 : order.Split(',').Length;
            interval = FormatInterval(ReadRespawnTimerInterval(rig.Manager));
            (bot1ActiveAfter, _) = ReadRowState(rig, BotId(1));
        }
        using (Rig rig = NewRig(Defaults))
        {
            Require(AddBot(rig, 4, 1, 1, 600) == BotPersistError.OK, "respawn bot 4 was not persisted");
            rig.Scene.AddPart(ObjectId(4));
            // An X below every parcel band, so GetLandObject answers null at 1024.
            WriteColumn(rig, BotId(4), "position_x", -5000.0);

            rig.Manager.LoadPersistentBots();
            StopRespawnTimer(rig.Manager);
            badOrder = ReadRespawnQueueOrder(rig.Manager);
            badInterval = FormatInterval(ReadRespawnTimerInterval(rig.Manager));
            (bot4Active, bot4Reason) = ReadRowState(rig, BotId(4));
        }

        lines.Scenario("respawn-pass");
        lines.Value("queued", queued);
        lines.Value("queue_order", order);
        lines.Value("interval_ms", interval);
        lines.Value("bot1_active_after_load", bot1ActiveAfter);
        lines.Value("bad_queue_order", badOrder);
        lines.Value("bad_interval_ms", badInterval);
        lines.Value("bad_bot4_active", bot4Active);
        lines.Value("bad_bot4_reason", bot4Reason);
    }

    /// <summary>The timer interval, or a marker when no timer was started.</summary>
    static string FormatInterval(double intervalMs) =>
        double.IsNaN(intervalMs) ? "<none>" : intervalMs.ToString(CultureInfo.InvariantCulture);

    /// <summary>Overwrite one column of one row through a second connection.</summary>
    static void WriteColumn(Rig rig, UUID botID, string column, object value)
    {
        using SQLiteConnection connection = OpenRead(rig.DbPath);
        using SQLiteCommand command = connection.CreateCommand();
        command.CommandText = $"UPDATE persistent_bots SET {column} = @value WHERE bot_id = @id";
        command.Parameters.AddWithValue("@value", value);
        command.Parameters.AddWithValue("@id", botID.ToString());
        command.ExecuteNonQuery();
    }

    /// <summary>The row's <c>active</c> flag and <c>deactivation_reason</c>.</summary>
    static (long Active, string Reason) ReadRowState(Rig rig, UUID botID)
    {
        using SQLiteConnection connection = OpenRead(rig.DbPath);
        using SQLiteCommand command = connection.CreateCommand();
        command.CommandText =
            "SELECT active, deactivation_reason FROM persistent_bots WHERE bot_id = @id";
        command.Parameters.AddWithValue("@id", botID.ToString());
        using SQLiteDataReader reader = command.ExecuteReader();
        if (!reader.Read())
            throw new InvalidOperationException($"bot {botID} has no row to read");
        long active = reader.GetInt64(0);
        string reason = reader.IsDBNull(1) ? "<null>" : reader.GetString(1);
        return (active, reason);
    }

    /// <summary>The row's three position components as the pin stored them.</summary>
    static string ReadPosition(Rig rig, UUID botID)
    {
        using SQLiteConnection connection = OpenRead(rig.DbPath);
        using SQLiteCommand command = connection.CreateCommand();
        command.CommandText =
            "SELECT position_x, position_y, position_z FROM persistent_bots WHERE bot_id = @id";
        command.Parameters.AddWithValue("@id", botID.ToString());
        using SQLiteDataReader reader = command.ExecuteReader();
        if (!reader.Read())
            throw new InvalidOperationException($"bot {botID} has no row to read");
        return string.Join(
            ",",
            Convert.ToDouble(reader.GetValue(0), CultureInfo.InvariantCulture).ToString("0.##", CultureInfo.InvariantCulture),
            Convert.ToDouble(reader.GetValue(1), CultureInfo.InvariantCulture).ToString("0.##", CultureInfo.InvariantCulture),
            Convert.ToDouble(reader.GetValue(2), CultureInfo.InvariantCulture).ToString("0.##", CultureInfo.InvariantCulture));
    }

    static Rig NewRig(string section, string databaseFile = DefaultDatabaseFile)
    {
        Purge(databaseFile);
        Rig rig = new();
        rig.DatabaseFile = databaseFile;
        rig.Scene = new Scene();
        // Qualified: `System.Globalization` also has a RegionInfo, and this file
        // imports both namespaces.
        rig.Scene.RegionInfo = new OpenSim.Framework.RegionInfo { RegionID = RegionID, RegionName = RegionName };
        rig.Land = new StubLandChannel();
        rig.Scene.LandChannel = rig.Land;
        rig.Bots = new BotManager();
        rig.Manager = new BotPersistenceManager();
        LoggerProvider.Clear();
        IConfigSource source = new IniConfigSource(new StringReader(section));
        rig.Manager.Initialize(rig.Scene, rig.Bots, source);
        rig.DbPath = ResolveDbPath(databaseFile);
        return rig;
    }

    /// <summary>Seats the owner as an agent of its own, with a look of its own.</summary>
    static void SeatOwner(Rig rig, UUID ownerID, string marker)
    {
        rig.Scene.AddPresence(
            ownerID,
            new ScenePresence
            {
                AbsolutePosition = new Vector3(0.5f, 0f, 0f),
                Rotation = new Quaternion(0f, 0f, 0f, 1f),
                Firstname = "Owner",
                Lastname = "Resident",
                ControllingClient = new StubClient(),
                Appearance = new AvatarAppearance { Marker = marker },
            });
    }

    /// <summary>
    /// Seats one bot and runs the pinned `SetPersistent` over it, returning the
    /// error code the pin answered. The bot is placed inside the parcel with this
    /// global id, because the pin resolves the parcel from the presence's absolute
    /// position at 271-272.
    /// </summary>
    static int AddBot(
        Rig rig,
        int bot,
        int owner,
        int parcel,
        int ttlSeconds,
        string marker = null,
        bool nullAppearance = false,
        bool throwOnPack = false)
    {
        UUID botID = BotId(bot);
        UUID ownerID = OwnerId(owner);
        StubParcel parcelSpec = rig.Land.Parcel(ParcelId(parcel), CreateObjectsFlag);
        ScenePresence presence = new()
        {
            AbsolutePosition = new Vector3(parcelSpec.MinX + 0.5f, 0f, 0f),
            Rotation = new Quaternion(0f, 0f, 0f, 1f),
            Firstname = "Bot",
            Lastname = "Resident",
            ControllingClient = new StubClient(),
        };
        if (!nullAppearance)
        {
            presence.Appearance = new AvatarAppearance { Marker = marker ?? "" };
            if (throwOnPack)
                presence.Appearance.ThrowOnPack = true;
        }

        rig.Scene.AddPresence(botID, presence);
        rig.Bots.SetOwner(botID, ownerID);
        return rig.Manager.SetPersistent(botID, ownerID, ScriptId(bot), ObjectId(bot), ttlSeconds);
    }

    static UUID BotId(int n) => UUID.Parse($"00000632-0000-4000-8000-000000b0{n:d4}");
    static UUID OwnerId(int n) => UUID.Parse($"00000632-0000-4000-8000-000000c0{n:d4}");
    static UUID ParcelId(int n) => UUID.Parse($"00000632-0000-4000-8000-000000d0{n:d4}");
    static UUID ScriptId(int n) => UUID.Parse($"00000632-0000-4000-8000-000000e0{n:d4}");
    static UUID ObjectId(int n) => UUID.Parse($"00000632-0000-4000-8000-000000f0{n:d4}");

    /// <summary>
    /// The per-region database path, rebuilt exactly as BotPersistenceManager.cs
    /// 147-152 builds it. The tool needs the path to open a second reader and to
    /// delete the file before the next run; the fixture records only its base name
    /// and a relation about its directory, never the absolute path.
    /// </summary>
    static string ResolveDbPath(string databaseFile)
    {
        string dbDir = Path.GetDirectoryName(
            Path.Combine(AppDomain.CurrentDomain.BaseDirectory, databaseFile));
        string dbName = Path.GetFileNameWithoutExtension(databaseFile);
        string dbExt = Path.GetExtension(databaseFile);
        return Path.Combine(dbDir ?? ".", $"{dbName}_{RegionID}{dbExt}");
    }

    static void Purge(string databaseFile)
    {
        string path = ResolveDbPath(databaseFile);
        foreach (string suffix in new[] { "", "-wal", "-shm" })
        {
            string candidate = path + suffix;
            if (File.Exists(candidate))
                File.Delete(candidate);
        }
    }

    static SQLiteConnection OpenRead(string path)
    {
        SQLiteConnection connection = new($"Data Source={path}");
        connection.Open();
        return connection;
    }

    static long CountRows(SQLiteConnection connection, string sql, string name, object value)
    {
        using SQLiteCommand command = connection.CreateCommand();
        command.CommandText = sql;
        command.Parameters.AddWithValue(name, value);
        object result = command.ExecuteScalar();
        if (result == null || result is DBNull)
            throw new InvalidOperationException("a COUNT(*) query answered no value");
        return Convert.ToInt64(result, CultureInfo.InvariantCulture);
    }

    static Times ReadTimes(Rig rig, UUID botID)
    {
        using SQLiteConnection connection = OpenRead(rig.DbPath);
        using SQLiteCommand command = connection.CreateCommand();
        command.CommandText =
            "SELECT created_at, updated_at, expires_at FROM persistent_bots WHERE bot_id = @id";
        command.Parameters.AddWithValue("@id", botID.ToString());
        using SQLiteDataReader reader = command.ExecuteReader();
        if (!reader.Read())
            throw new InvalidOperationException($"bot {botID} has no row to read");
        object created = reader.GetValue(0);
        object updated = reader.GetValue(1);
        object expires = reader.GetValue(2);
        return new Times
        {
            Created = Text(created),
            Updated = Text(updated),
            Expires = Text(expires),
            CreatedIsNull = created is DBNull,
            UpdatedIsNull = updated is DBNull,
            ExpiresIsNull = expires is DBNull,
        };
    }

    static byte[] ReadAppearance(Rig rig, UUID botID)
    {
        using SQLiteConnection connection = OpenRead(rig.DbPath);
        using SQLiteCommand command = connection.CreateCommand();
        command.CommandText = "SELECT appearance_data FROM persistent_bots WHERE bot_id = @id";
        command.Parameters.AddWithValue("@id", botID.ToString());
        object value = command.ExecuteScalar();
        if (value == null || value is DBNull)
            return null;
        return (byte[])value;
    }

    /// <summary>
    /// The strict decode: a byte sequence that is not valid UTF-8 throws here
    /// rather than silently becoming replacement characters, so the recorded
    /// relation means something.
    /// </summary>
    static string DecodeUtf8(byte[] bytes) => new UTF8Encoding(false, true).GetString(bytes);

    static long DiffTicks(Times row) =>
        row.ExpiresIsNull ? long.MinValue : (Parse(row.Expires) - Parse(row.Created)).Ticks;

    static DateTime Parse(string text) =>
        DateTime.Parse(text, CultureInfo.InvariantCulture, DateTimeStyles.RoundtripKind);

    /// <summary>
    /// Whether the pin's `ToString("o")` at 358-361 survives a parse and a
    /// re-format unchanged — the relation that says the column holds the round-trip
    /// format without recording a timestamp.
    /// </summary>
    static bool RoundTrips(string text)
    {
        if (string.IsNullOrEmpty(text))
            return false;
        try
        {
            return Parse(text).ToString("o", CultureInfo.InvariantCulture) == text;
        }
        catch (Exception)
        {
            return false;
        }
    }

    static string Text(object value) =>
        value == null || value is DBNull ? "" : Convert.ToString(value, CultureInfo.InvariantCulture);

    static long Number(object value) =>
        value == null || value is DBNull ? 0 : Convert.ToInt64(value, CultureInfo.InvariantCulture);

    static string DefaultText(object value) =>
        value == null || value is DBNull ? "none" : Convert.ToString(value, CultureInfo.InvariantCulture);

    /// <summary>
    /// Newlines and tabs escaped so a whole SQL statement fits one fixture line.
    /// </summary>
    static string Escape(string sql) => sql.Replace("\n", "\\n").Replace("\t", "\\t");

    static object PrivateField(BotPersistenceManager manager, string name)
    {
        FieldInfo info = typeof(BotPersistenceManager).GetField(
            name, BindingFlags.NonPublic | BindingFlags.Instance);
        if (info == null)
            throw new InvalidOperationException($"{name} is not a private instance field of the compiled pin");
        return info.GetValue(manager);
    }

    /// <summary>
    /// The bot ids in <c>m_respawnQueue</c> (103) in dequeue order, the order
    /// <c>LoadPersistentBots</c> (982-996) built from the SELECT's
    /// <c>created_at ASC</c> (931). Q633.
    /// </summary>
    static string ReadRespawnQueueOrder(BotPersistenceManager manager)
    {
        object queue = PrivateField(manager, "m_respawnQueue");
        if (queue is not Queue<PersistentBotRecord> records)
            return "<none>";
        var ids = new List<string>();
        foreach (PersistentBotRecord record in records)
            ids.Add(record.BotID.ToString());
        return string.Join(",", ids);
    }

    /// <summary>
    /// The interval <c>m_respawnTimer</c> (102) was started at, the pin's
    /// <c>1000.0 / Math.Max(1, m_respawnRate)</c> (1011). NaN when no timer was
    /// started, which is the pin's <c>toSpawn == 0</c> early return (1000-1005).
    /// Q633.
    /// </summary>
    static double ReadRespawnTimerInterval(BotPersistenceManager manager)
    {
        object timer = PrivateField(manager, "m_respawnTimer");
        return timer is System.Timers.Timer respawn ? respawn.Interval : double.NaN;
    }

    /// <summary>
    /// Stop <c>m_respawnTimer</c> (102) so a tick cannot spawn the queue out from
    /// under the reading. Q633.
    /// </summary>
    static void StopRespawnTimer(BotPersistenceManager manager)
    {
        object timer = PrivateField(manager, "m_respawnTimer");
        if (timer is System.Timers.Timer respawn)
            respawn.Stop();
    }

    static void Require(bool condition, string message)
    {
        if (!condition)
            throw new InvalidOperationException(message);
    }

    // --- the rig type --------------------------------------------------------

    sealed class Rig : IDisposable
    {
        public Scene Scene;
        public StubLandChannel Land;
        public BotManager Bots;
        public BotPersistenceManager Manager;
        public string DatabaseFile;
        public string DbPath;

        public bool Enabled => Manager.IsEnabled();

        public bool Initialized => (bool)PrivateField(Manager, "m_initialized");

        public int ReadInt(string name) => Convert.ToInt32(PrivateField(Manager, name), CultureInfo.InvariantCulture);

        public bool ReadBool(string name) => (bool)PrivateField(Manager, name);

        public string ReadString(string name) => (string)PrivateField(Manager, name);

        public int LogCount => LoggerProvider.Messages().Count;

        public bool LoggedMissingSection => AnyMessage("No [BotPersistence] section");

        public bool LoggedDisabledInConfig => AnyMessage("Disabled in config.");

        /// <summary>The 159-160 line: the database opened and the schema ran.</summary>
        public bool LoggedInitialized => AnyMessage("Initialized for region");

        /// <summary>The 164 line: the catch that sets <c>m_gridEnabled</c> false.</summary>
        public bool LoggedInitializeFailure => AnyMessage("Failed to initialize database");

        /// <summary>The database files this run's <c>DatabaseFile</c> produced.</summary>
        /// <remarks>
        /// The extension comes from the configured name, not from a literal
        /// <c>.db</c>, so a <c>DatabaseFile</c> whose own name is all extension
        /// (`.hidden`) is found by the file the pin really created rather than
        /// missed by a glob that assumed the default's shape.
        /// </remarks>
        private string[] Created()
        {
            string stem = Path.GetFileNameWithoutExtension(DatabaseFile);
            string ext = Path.GetExtension(DatabaseFile);
            return Directory.GetFiles(
                AppDomain.CurrentDomain.BaseDirectory, $"{stem}_{RegionID}{ext}");
        }

        public bool FileCreated => Created().Length > 0;

        public string CreatedBaseName => Created().Length == 1 ? Path.GetFileName(Created()[0]) : "";

        /// <summary>
        /// Whether the created file sits in the directory <c>DatabaseFile</c>
        /// resolves against — the 147-148 combination — without naming it.
        /// </summary>
        public bool DirMatchesResolved
        {
            get
            {
                string[] created = Created();
                if (created.Length != 1)
                    return false;
                string expected = Path.GetDirectoryName(
                    Path.Combine(AppDomain.CurrentDomain.BaseDirectory, DatabaseFile));
                return string.Equals(
                    Path.GetFullPath(Path.GetDirectoryName(created[0])),
                    Path.GetFullPath(expected ?? "."),
                    StringComparison.Ordinal);
            }
        }

        public string JournalMode()
        {
            using SQLiteConnection connection = OpenRead(DbPath);
            using SQLiteCommand command = connection.CreateCommand();
            command.CommandText = "PRAGMA journal_mode;";
            object value = command.ExecuteScalar();
            return value == null || value is DBNull
                ? ""
                : Convert.ToString(value, CultureInfo.InvariantCulture).ToLowerInvariant();
        }

        public long CountRegion(string regionID)
        {
            using SQLiteConnection connection = OpenRead(DbPath);
            return CountRows(
                connection,
                "SELECT COUNT(*) FROM persistent_bots WHERE region_id = @rid AND active = 1",
                "@rid", regionID);
        }

        public long CountOwner(UUID ownerID, string regionID)
        {
            using SQLiteConnection connection = OpenRead(DbPath);
            using SQLiteCommand command = connection.CreateCommand();
            command.CommandText =
                "SELECT COUNT(*) FROM persistent_bots "
                + "WHERE owner_id = @oid AND region_id = @rid AND active = 1";
            command.Parameters.AddWithValue("@oid", ownerID.ToString());
            command.Parameters.AddWithValue("@rid", regionID);
            object result = command.ExecuteScalar();
            if (result == null || result is DBNull)
                throw new InvalidOperationException("the owner COUNT(*) query answered no value");
            return Convert.ToInt64(result, CultureInfo.InvariantCulture);
        }

        public long CountParcel(string parcelID)
        {
            using SQLiteConnection connection = OpenRead(DbPath);
            return CountRows(
                connection,
                "SELECT COUNT(*) FROM persistent_bots WHERE parcel_id = @pid AND active = 1",
                "@pid", parcelID);
        }

        /// <summary>
        /// How many rows carry this bot's id, active or not. The pin's DELETE at
        /// 400-405 removes the row rather than clearing <c>active</c>, so a
        /// removal that answered OK and left the row would show here as 1.
        /// </summary>
        public long CountBot(UUID botID)
        {
            using SQLiteConnection connection = OpenRead(DbPath);
            return CountRows(
                connection,
                "SELECT COUNT(*) FROM persistent_bots WHERE bot_id = @bid",
                "@bid", botID.ToString());
        }

        private static bool AnyMessage(string fragment)
        {
            foreach (string message in LoggerProvider.Messages())
            {
                if (message.Contains(fragment, StringComparison.Ordinal))
                    return true;
            }

            return false;
        }

        public void Dispose()
        {
            object db = PrivateField(Manager, "m_db");
            if (db is SQLiteConnection connection)
            {
                try
                {
                    connection.Close();
                }
                catch (Exception)
                {
                }

                try
                {
                    connection.Dispose();
                }
                catch (Exception)
                {
                }
            }

            Purge(DatabaseFile);
        }
    }

    sealed class Column
    {
        public string Name;
        public string Type;
        public long NotNull;
        public string Default;
        public long PrimaryKey;
    }

    sealed class Index
    {
        public string Name;

        /// <summary>True for SQLite's own implicit indexes, whose sql is NULL.</summary>
        public bool SqlIsNull;

        public string Sql;
    }

    /// <summary>The three timestamp columns of one row, with the expiry's nullity.</summary>
    sealed class Times
    {
        public string Created;
        public string Updated;
        public string Expires;
        public bool CreatedIsNull;
        public bool UpdatedIsNull;
        public bool ExpiresIsNull;
    }

    /// <summary>
    /// The fixture text as it is appended: `key value` lines under a
    /// `scenario <name>` heading, the format fixtures/npc uses.
    /// </summary>
    sealed class Lines
    {
        private readonly StringBuilder m_text = new();

        public void Header(string key, string value) => Raw($"{key} {value}");

        public void Scenario(string name) => Raw($"scenario {name}");

        public void Raw(string line) => m_text.Append(line).Append('\n');

        public void Value(string key, string value) => Raw($"{key} {value}");

        public void Value(string key, long value) =>
            Raw($"{key} {value.ToString(CultureInfo.InvariantCulture)}");

        public void Value(string key, int value) =>
            Raw($"{key} {value.ToString(CultureInfo.InvariantCulture)}");

        public void Value(string key, bool value) =>
            Raw($"{key} {(value ? "true" : "false")}");

        public void Flag(string key, bool value) => Value(key, value);

        public override string ToString() => m_text.ToString();
    }
}
