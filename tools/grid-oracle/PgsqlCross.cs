// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// Cross-reads one PostgreSQL regions table with the Rust provider: the pinned
// plugin writes and the Rust provider reads and checks, then the reverse.
// The plugin's constructor runs the GridStore migration.

using System.Globalization;
using System.Threading;
using System.Threading.Tasks;
using OpenMetaverse;
using OpenSim.Data;
using OpenSim.Data.PGSQL;
using OpenSim.Framework;

static class PgsqlCross
{
    public static int Run(string phase, string prefix, string realm)
    {
        // The plugin formats integers through the process culture in places;
        // the invariant culture keeps every recorded spelling deterministic.
        CultureInfo.CurrentCulture = CultureInfo.InvariantCulture;
        string connection = Environment.GetEnvironmentVariable("FERROAN_REGIONS_ADO_POSTGRES")
            ?? throw new InvalidOperationException("Set FERROAN_REGIONS_ADO_POSTGRES");
        var store = new PGSQLRegionData(connection, realm);
        UUID Id(int suffix) => UUID.Parse(prefix + suffix.ToString("x2"));

        var alpha = Id(1);
        var beta = Id(2);
        var gamma = Id(3);
        var delta = Id(4);
        var epsilon = Id(5);
        var zeta = Id(6);
        var pct = Id(7);
        var underscore = Id(8);
        var wide = Id(9);
        var scope = Id(12);
        var handle = Id(19);
        var coerce = Id(21);
        var evil = Id(23);

        static RegionData Row(UUID id, string name, int x, int y, int sizeX, int sizeY,
                              UUID scopeId, Dictionary<string, object> data) => new()
        {
            RegionID = id,
            ScopeID = scopeId,
            RegionName = name,
            posX = x,
            posY = y,
            sizeX = sizeX,
            sizeY = sizeY,
            Data = data,
        };

        // No `regionHandle` in the default field list: the pin refuses a
        // store whose string cell reaches the `bigint` column (TB281), so
        // the plugin's own rows leave it out. The handle is exercised by the
        // two dedicated seed checks — the refused string shape and the
        // boxed-`ulong` shape that writes — and by the row Rust writes with
        // the handle as text, which the `read-rust` phase reads back (D175).
        static Dictionary<string, object> Fields(int flags) => new()
        {
            ["Token"] = "token",
            ["flags"] = flags.ToString(CultureInfo.InvariantCulture),
            ["serverPort"] = "8002",
        };

        void Check(bool condition, string step)
        {
            if (!condition)
            {
                Console.Error.WriteLine("Grid check failed: " + step);
                throw new InvalidOperationException("Grid cross-read mismatch");
            }
        }

        static string Names(List<RegionData> regions) =>
            string.Join(",", regions.Select(r => r.RegionName));

        switch (phase)
        {
            case "seed":
                // TB281, first shape: a store whose field map holds a `bigint`
                // column as text builds a Varchar-typed parameter carrying
                // Int64, which Npgsql 10.0.4 refuses inside ExecuteNonQuery.
                // The outer catch swallows it and Store answers true without
                // writing — not even the update runs, so a new row stays new.
                var handleData = Fields(0);
                handleData["regionHandle"] = "4398046513152";
                var handleRow = Row(handle, "Handle Region", 9000, 4200, 256, 256,
                                    UUID.Zero, handleData);
                Check(store.Store(handleRow), "a store holding a string bigint field answers true");
                Check(store.Get(handle, UUID.Zero) == null, "and writes nothing");
                Console.WriteLine(
                    "grid seed: a string bigint field refuses the write and Store answers true (TB281)");

                // The boxed ulong that GridService.RegionInfo2RegionData (755)
                // produces is the one value shape DbtypeFromType maps to
                // Bigint, and it writes.
                handleRow.Data["regionHandle"] = 4398046513152UL;
                Check(store.Store(handleRow), "a store holding a boxed ulong handle answers true");
                var handleRead = store.Get(handle, UUID.Zero)!;
                Check((string)handleRead.Data["regionHandle"] == "4398046513152",
                    "the ulong handle writes and reads back as text");
                Console.WriteLine("grid seed: the boxed ulong bigint field writes (the registration path's shape)");

                // A field name that is not one identifier: the pin
                // interpolates it into the statement and the parameter text,
                // the statement fails, the catch swallows it, and Store
                // answers true with nothing written.
                var evilData = Fields(0);
                evilData["evil name"] = "x";
                Check(store.Store(Row(evil, "Evil Region", 9900, 4200, 256, 256,
                                     UUID.Zero, evilData)),
                    "a field name that is not an identifier still answers true");
                Check(store.Get(evil, UUID.Zero) == null, "and writes nothing");
                Console.WriteLine("grid seed: a non-identifier field name refuses the write, true (TB282's family)");

                // A full row. regionRecvKey and the nullable texture uuids
                // are left out, so the insert leaves them NULL and the read
                // answers "" for them: a NULL cell reads as the empty string
                // on this provider, never as null. The uuid columns whose
                // default is the nil id read that id back.
                var alphaData = Fields(5);
                alphaData["serverIP"] = "10.0.0.1";
                alphaData["access"] = "3";
                var alphaRow = Row(alpha, "Alpha Region", 4200, 4200, 256, 256, UUID.Zero, alphaData);
                Check(store.Store(alphaRow), "store alpha");
                // PostgreSQL's UPDATE counts the rows it matched, so a
                // re-store of an unchanged row still answers one and Store
                // stops there.
                Check(store.Store(alphaRow), "re-store of an unchanged row answers true");

                // The update sets locX, locY, sizeX, sizeY and the caller's
                // fields, and binds :regionName without ever naming the
                // column, so a second store under another name keeps the
                // inserted one.
                alphaRow.RegionName = "Alpha Renamed";
                Check(store.Store(alphaRow), "a re-store under a new name answers true");
                Check(store.Get(alpha, UUID.Zero)!.RegionName == "Alpha Region",
                    "the update never sets regionName");
                alphaRow.RegionName = "Alpha Region";
                Check(store.Store(alphaRow), "the name is put back for the next checks");

                // The pin cuts no name: a 200-character name fails the insert
                // against the varchar(128) column, the inner catch swallows
                // it, Store answers true, and the row is not written — where
                // MySQL cuts to 128 and writes (TB282).
                var longName = new string('B', 200);
                var betaRow = Row(beta, longName, 4600, 4200, 256, 256, UUID.Zero, Fields(2));
                Check(store.Store(betaRow), "a 200-character name still answers true");
                Check(betaRow.RegionName.Length == 200, "and the caller's name is whole");
                Check(store.Get(beta, UUID.Zero) == null, "the row was not written");
                Console.WriteLine("grid seed: the over-long name is refused by the column and swallowed (TB282)");
                // Exactly 128 characters fit the column, and the row is
                // stored whole.
                betaRow.RegionName = new string('B', 128);
                Check(store.Store(betaRow), "a 128-character name stores");
                Check(store.Get(beta, UUID.Zero)!.RegionName.Length == 128, "the column holds 128");

                // An empty field list leaves an empty identifier in the
                // column list and a trailing comma and colon in the value
                // list; the statement fails — PostgreSQL reports a
                // zero-length delimited identifier, measured — the insert
                // catch swallows it, and Store answers true, PostgreSQL's
                // counterpart of MySQL's false (TB269, TB282).
                var gammaRow = Row(gamma, "Gamma Region", 4200, 4600, 256, 256, UUID.Zero, new());
                gammaRow.Data["uuid"] = gamma.ToString();
                gammaRow.Data["regionName"] = "Gamma Region";
                Check(store.Store(gammaRow), "store with an empty field list answers true");
                Check(store.Get(gamma, UUID.Zero) == null, "the refused row was not written");

                // The version 10 columns have defaults where MySQL v11 has
                // NOT NULL without one: a row with only serverIP stores, the
                // Token cell reads the column default "0", the flags cell the
                // default "0", and the unwritten handle cell reads "".
                var deltaRow = Row(delta, "Delta Region", 4200, 5000, 256, 256, UUID.Zero,
                    new() { ["serverIP"] = "10.0.0.9" });
                Check(store.Store(deltaRow), "a row without Token and regionHandle stores on PostgreSQL");
                var deltaRead = store.Get(delta, UUID.Zero)!;
                Check((string)deltaRead.Data["Token"] == "0", "the Token column default fills the cell");
                Check((string)deltaRead.Data["flags"] == "0", "the flags cell is the column default");
                Check((string)deltaRead.Data["regionHandle"] == "", "a NULL cell reads as the empty string");

                var epsilonRow = Row(epsilon, "Epsilon Region", 4200, 4200, 256, 256, scope, Fields(1025));
                Check(store.Store(epsilonRow), "store epsilon");
                Check(store.Get(epsilon, UUID.Zero) != null, "a zero scope reads every row");
                Check(store.Get(epsilon, scope) != null, "the row's own scope reads it");
                Check(store.Get(alpha, scope) == null, "another scope does not read alpha");

                var zetaRow = Row(zeta, "Zeta Region", 4200, 5400, 256, 256, UUID.Zero, Fields(0));
                Check(store.Store(zetaRow), "store zeta");
                Check(store.Delete(zeta), "delete zeta");
                Check(!store.Delete(zeta), "delete zeta again");

                Check(store.Store(Row(pct, "50%off", 8000, 4200, 256, 256, UUID.Zero,
                    Fields(0))), "store pct");
                Check(store.Store(Row(underscore, "AlphaXRegion", 8000, 4600, 256, 256, UUID.Zero,
                    Fields(0))), "store underscore");
                Check(store.Store(Row(wide, "Wide Region", 1200, 6000, 4000, 256, UUID.Zero,
                    Fields(512))), "store wide");

                // The typed parameters from INFORMATION_SCHEMA (Store
                // 319–322): an unparseable integer binds as zero, a padded one
                // as it parses, a compact upper-case uuid as the hyphenated
                // id, an unparseable uuid as the nil UUID, and a text cell
                // keeps its spaces.
                var coerceData = new Dictionary<string, object>
                {
                    ["Token"] = "token",
                    ["flags"] = "0",
                    ["serverPort"] = "not-a-number",
                    ["access"] = " +7 ",
                    ["regionMapTexture"] = "6BA7B8109DAD11D180B400C04FD430C8",
                    ["parcelMapTexture"] = "not-a-uuid",
                    ["viewerLocalAddress"] = "  padded  ",
                };
                Check(store.Store(Row(coerce, "Coerce Region", 9400, 4200, 256, 256,
                                      UUID.Zero, coerceData)), "store the coercion row");
                var coerceRead = store.Get(coerce, UUID.Zero)!;
                Check((string)coerceRead.Data["serverPort"] == "0", "an unparseable integer binds as zero");
                Check((string)coerceRead.Data["access"] == "7", "a padded integer binds as it parses");
                Check((string)coerceRead.Data["regionMapTexture"] == "6ba7b810-9dad-11d1-80b4-00c04fd430c8",
                    "a compact upper-case uuid binds as the hyphenated id");
                Check((string)coerceRead.Data["parcelMapTexture"] == "00000000-0000-0000-0000-000000000000",
                    "an unparseable uuid binds as the nil UUID");
                Check((string)coerceRead.Data["viewerLocalAddress"] == "  padded  ",
                    "a text cell keeps its spaces");

                // The statement carries no ESCAPE clause (98): PostgreSQL
                // applies its own default escape, the backslash, so
                // EscapeForLike output behaves as it does under MySQL's
                // explicit escape (measured: '50%off' like '50\%off' is true,
                // and 'a\xzb' like 'a\xzb' is false).
                Check(Names(store.Get(Util.EscapeForLike("50%off"), UUID.Zero)) == "50%off",
                    "an escaped percent matches the literal");
                Check(Names(store.Get("Alpha_Region", UUID.Zero)) == "Alpha Region,AlphaXRegion",
                    "an unescaped underscore is a wildcard");
                var literal = store.Get(Util.EscapeForLike("Alpha_Region"), UUID.Zero);
                Check(literal.Count == 0, "an escaped underscore matches nothing");
                Check(Names(store.Get("%pha Reg%", UUID.Zero)) == "Alpha Region",
                    "a percent pattern matches");

                var specific = store.GetSpecific("ALPHA REGION", UUID.Zero);
                Check(specific != null && specific.RegionID == alpha, "GetSpecific folds case");
                Check(store.GetSpecific("Alpha Region", scope) == null, "GetSpecific honours the scope");

                var at = store.Get(4250, 4250, UUID.Zero);
                Check(at != null && at.RegionID == alpha, "GetAt finds the containing row");
                var scopedAt = store.Get(4250, 4250, scope);
                Check(scopedAt != null && scopedAt.RegionID == epsilon, "GetAt honours the scope");
                // The search reaches MaximumRegionSize below the point, which is
                // what finds a region whose locX is far below it.
                var moved = store.Get(5100, 6100, UUID.Zero);
                Check(moved != null && moved.RegionID == wide, "GetAt widens by MaximumRegionSize");

                var range = store.Get(5100, 6000, 5100, 6100, UUID.Zero);
                Check(range.Count == 1 && range[0].RegionID == wide, "GetRange widens and filters");

                Check(Names(store.GetDefaultRegions(UUID.Zero)) == "Alpha Region,Epsilon Region",
                    "default regions");
                Check(Names(store.GetDefaultRegions(scope)) == "Epsilon Region",
                    "default regions in a scope");
                Check(Names(store.GetOnlineRegions(UUID.Zero)) == "Alpha Region", "online regions");
                Check(Names(store.GetFallbackRegions(UUID.Zero)) == new string('B', 128),
                    "fallback regions");
                Check(Names(store.GetHyperlinks(UUID.Zero)) == "Wide Region", "hyperlinks");
                Check(Names(store.GetDefaultHypergridRegions(UUID.Zero)) == "Epsilon Region",
                    "default hypergrid regions");

                var read = store.Get(alpha, UUID.Zero)!;
                Check((string)read.Data["regionRecvKey"] == "", "a NULL cell reads as the empty string");
                Check((string)read.Data["regionHandle"] == "",
                    "the handle cell that was never written reads as empty");
                Check((string)read.Data["originUUID"] == "00000000-0000-0000-0000-000000000000",
                    "a uuid column default reads as the nil id");
                Check((string)read.Data["serverPort"] == "8002", "an integer cell reads as text");
                Check(read.Data.Count == 33, "the field map holds the other 33 columns");

                // The column list is filled, then published whole (261–270,
                // bc1f2d6eb3 on develop, TB8): concurrent first reads on a
                // fresh instance never see a partial list. Eight threads race
                // the first reads of a second instance, and every row they get
                // back holds the whole 33-cell map.
                var fresh = new PGSQLRegionData(connection, realm);
                var failures = 0;
                // `OpenMetaverse` holds a `Parallel` of its own, so the
                // task-library one is named in full.
                System.Threading.Tasks.Parallel.For(0, 8, _ =>
                {
                    for (var i = 0; i < 4; i++)
                    {
                        var row = fresh.GetSpecific("Alpha Region", UUID.Zero);
                        if (row == null || row.Data.Count != 33)
                            Interlocked.Increment(ref failures);
                        foreach (var listed in fresh.Get("%pha%", UUID.Zero))
                            if (listed.Data.Count != 33)
                                Interlocked.Increment(ref failures);
                    }
                });
                Check(failures == 0, "concurrent first reads all see the whole column list");
                Console.WriteLine("grid seed: eight threads racing the first reads all saw 33 fields");
                break;

            case "read-rust":
                var one = store.Get(Id(10), UUID.Zero);
                Check(one != null, "Rust wrote rust-one");
                Check(one!.RegionName == "Rust One", "Rust wrote the name");
                Check(one.posX == 7000 && one.posY == 4200 && one.sizeX == 256 && one.sizeY == 256,
                    "Rust wrote the position");
                Check(one.ScopeID == UUID.Zero, "Rust wrote a zero scope");
                Check(one.Data["serverPort"] as string == "8004", "Rust wrote a field");
                Check(one.Data["Token"] as string == "token-rust-one", "Rust wrote Token");
                Check((string)one.Data["regionRecvKey"] == "",
                    "a NULL cell reads as the empty string");
                Check((string)one.Data["regionHandle"] == "",
                    "the handle column reads as the empty string");

                var two = store.Get(Id(11), UUID.Zero);
                Check(two != null && two.RegionName.Length == 128, "Rust's 128-character name is stored whole");
                Check(two!.RegionName == new string('R', 128), "the column holds 128 characters");

                // Rust's 129-character row: the insert failed against the
                // column and the store swallowed it, so nothing was written
                // and Store answered true (TB282).
                Check(store.Get(Id(20), UUID.Zero) == null,
                    "the over-long name Rust stored was not written");

                // Rust's evil-named row: the same refusal, from this side.
                Check(store.Get(Id(24), UUID.Zero) == null,
                    "the evil-named row Rust stored was not written");

                Check(Names(store.Get("rust%", UUID.Zero)) == "Rust One",
                    "a Rust row answers a name search");
                var rustAt = store.Get(7100, 4250, UUID.Zero);
                Check(rustAt != null && rustAt.RegionID == Id(10), "a Rust row answers GetAt");
                var rustRange = store.Get(6900, 4100, 7200, 4700, UUID.Zero);
                Check(rustRange.Count == 2, "GetRange sees both Rust rows");
                var online = store.GetOnlineRegions(UUID.Zero);
                Check(online.Count == 2, "the flag list holds the Rust row and alpha");
                Check(Names(online) == "Alpha Region,Rust One", "the online list in heap order");

                // Written with no position at all. RunCommand reads locX with
                // Convert.ToInt32, and DBNull.ToInt32 throws (TB271).
                string bare = null;
                try
                {
                    store.Get(Id(13), UUID.Zero);
                }
                catch (InvalidCastException e)
                {
                    bare = e.GetType().Name;
                }
                Check(bare == "InvalidCastException", "a NULL position throws on the pin");

                // A NULL ScopeID cell: the uuid column reads DBNull, whose
                // text is empty, and UUID.TryParse answers the nil UUID. The
                // row is readable, under the zero scope and no other — a
                // non-zero scope clause never matches NULL.
                var nullScope = store.Get(Id(18), UUID.Zero);
                Check(nullScope != null && nullScope.ScopeID == UUID.Zero,
                    "a NULL ScopeID cell reads as the nil UUID");
                Check(store.Get(Id(18), scope) == null, "the nil-scope row answers no non-zero scope");
                Check(store.Get(Id(18), Id(16)) == null, "and no other either");

                // The caller's map still carried the nine reserved keys; the
                // pinned Store removes them, so the row holds the other 33.
                var reserved = store.Get(Id(14), UUID.Zero);
                Check(reserved != null && reserved.Data.Count == 33,
                    "the reserved keys never reached the row");
                Check(reserved!.RegionName == "Reserved", "the row reads the name it was stored under");

                // Rust wrote this one under a scope. Get adds
                // `and "ScopeID" = :scopeID` only when the scope it is asked
                // for is not zero, so a zero scope reads no clause.
                var scopedRow = store.Get(Id(15), scope);
                Check(scopedRow != null && scopedRow.RegionName == "Scoped Region",
                    "Rust wrote a row under a scope");
                Check(scopedRow != null && scopedRow.ScopeID == scope, "the row carries that scope");
                Check(store.Get(Id(15), UUID.Zero) != null, "a zero scope reads no ScopeID clause");
                Check(store.Get(Id(15), Id(16)) == null,
                    "another non-zero scope does not read the row");
                // The update matches nothing under another scope, the insert
                // collides with the primary key on uuid, and the inner catch
                // swallows it: Store answers true where MySQL's answers false
                // (TB282), and the row is unchanged — the update never ran.
                Check(store.Store(Row(Id(15), "Scoped Region", 8000, 5000, 256, 256, Id(16),
                                      Fields(0))),
                    "a re-store under another scope answers true");
                var still = store.Get(Id(15), scope)!;
                Check(still.RegionName == "Scoped Region" && still.posX == 8000 && still.posY == 5000,
                    "the row the collided insert left is unchanged");

                // Rust's coercion row: the same folds the pin's own store
                // performed, so the cells read back the same.
                var rustCoerce = store.Get(Id(22), UUID.Zero)!;
                Check((string)rustCoerce.Data["serverPort"] == "0", "Rust's unparseable integer bound as zero");
                Check((string)rustCoerce.Data["access"] == "7", "Rust's padded integer bound as it parses");
                Check((string)rustCoerce.Data["regionMapTexture"] == "6ba7b810-9dad-11d1-80b4-00c04fd430c8",
                    "Rust's compact uuid bound as the hyphenated id");
                Check((string)rustCoerce.Data["parcelMapTexture"] == "00000000-0000-0000-0000-000000000000",
                    "Rust's unparseable uuid bound as the nil UUID");
                Check((string)rustCoerce.Data["viewerLocalAddress"] == "  padded rust  ",
                    "Rust's text cell kept its spaces");

                // The Rust-writes, C#-reads handle row (TB281's fix, D175):
                // Ferroan binds the bigint cell as the Int64 long.TryParse of
                // its text and writes the row the pin's own store of the same
                // string shape refuses (checked in the seed above). The pinned
                // plugin reads the cell back, and it equals the one the plugin
                // wrote through the boxed-ulong registration shape: the two
                // writes are the same bytes in the column, which is what
                // registration through either store produces.
                var rustHandle = store.Get(Id(25), UUID.Zero);
                Check(rustHandle != null, "Rust wrote the handle row");
                Check(rustHandle!.RegionName == "Handle Rust Region",
                    "the handle row reads its name");
                var pluginHandle = store.Get(handle, UUID.Zero);
                Check(pluginHandle != null, "the plugin's boxed-ulong handle row reads");
                Check((string)rustHandle.Data["regionHandle"] == "4398046513152",
                    "the pinned plugin reads the handle Rust wrote back");
                Check((string)rustHandle.Data["regionHandle"]
                        == (string)pluginHandle!.Data["regionHandle"],
                    "the handle Rust wrote equals the handle the plugin's registration shape wrote");

                // The empty-cell fold, from this side: alpha's handle cell
                // read as "" through Rust and re-stored, binds as the zero
                // the parse answers (D175's departure — the pin refuses that
                // store and leaves the cell NULL).
                Check((string)store.Get(alpha, UUID.Zero)!.Data["regionHandle"] == "0",
                    "the re-store of the empty handle cell bound as zero");

                Check(store.Delete(Id(11)), "C# deletes the row Rust wrote");
                break;

            case "after-rust":
                Check(store.Get(Id(11), UUID.Zero) == null, "the row C# deleted is gone");
                Check(store.Get(Id(10), UUID.Zero) != null, "the other Rust row remains");
                Check(!store.Delete(Id(11)), "deleting it again answers false");
                break;

            default:
                return 2;
        }
        return 0;
    }
}