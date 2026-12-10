// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// Cross-reads one MySQL regions table with the Rust provider: the pinned
// plugin writes and the Rust provider reads and checks, then the reverse.

using System.Globalization;
using OpenMetaverse;
using OpenSim.Data;
using OpenSim.Data.MySQL;
using OpenSim.Framework;

static class MysqlCross
{
    public static int Run(string phase, string prefix, string realm)
    {
        // The plugin formats and reads integers through the process culture.
        CultureInfo.CurrentCulture = CultureInfo.InvariantCulture;
        string connection = Environment.GetEnvironmentVariable("FERROAN_REGIONS_ADO_MYSQL")
            ?? throw new InvalidOperationException("Set FERROAN_REGIONS_ADO_MYSQL");
        var store = new MySqlRegionData(connection, realm);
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

        static Dictionary<string, object> Fields(string handle, int flags) => new()
        {
            ["regionHandle"] = handle,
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
                // A full row. regionRecvKey and originUUID are left out, so the
                // insert stores NULL and the read answers null for them.
                var alphaData = Fields("4398046513152", 5);
                alphaData["serverIP"] = "10.0.0.1";
                alphaData["access"] = "3";
                var alphaRow = Row(alpha, "Alpha Region", 4200, 4200, 256, 256, UUID.Zero, alphaData);
                Check(store.Store(alphaRow), "store alpha");
                // MySqlConnector reports found rows, so an update that changes
                // nothing still answers one and Store stops there.
                bool restored = store.Store(alphaRow);
                Console.WriteLine($"grid seed: re-store of an unchanged row answers {restored}");
                Check(restored, "re-store of an unchanged row answers true");

                // The update sets locX, locY, sizeX, sizeY and the caller's
                // fields, and binds ?regionName without ever naming the column,
                // so a second store under another name keeps the inserted one.
                alphaRow.RegionName = "Alpha Renamed";
                Check(store.Store(alphaRow), "a re-store under a new name answers true");
                Check(store.Get(alpha, UUID.Zero)!.RegionName == "Alpha Region",
                    "the update never sets regionName");
                alphaRow.RegionName = "Alpha Region";
                Check(store.Store(alphaRow), "the name is put back for the next checks");

                // The caller's name is cut to 128 characters, and the column is
                // varchar(128), so both the object and the row agree.
                var longName = new string('B', 200);
                var betaRow = Row(beta, longName, 4600, 4200, 256, 256, UUID.Zero,
                    Fields("4398046517376", 2));
                Check(store.Store(betaRow), "store beta");
                Check(betaRow.RegionName.Length == 128, "Store cut the caller's name to 128");
                Check(store.Get(beta, UUID.Zero)!.RegionName.Length == 128, "stored name is 128");

                // An empty field list leaves a trailing comma in the insert.
                var gammaRow = Row(gamma, "Gamma Region", 4200, 4600, 256, 256, UUID.Zero, new());
                gammaRow.Data["uuid"] = gamma.ToString();
                gammaRow.Data["regionName"] = "Gamma Region";
                Check(!store.Store(gammaRow), "store with an empty field list answers false");
                Check(store.Get(gamma, UUID.Zero) == null, "the refused row was not written");

                // regionHandle and Token are NOT NULL with no default.
                var deltaRow = Row(delta, "Delta Region", 4200, 5000, 256, 256, UUID.Zero,
                    new() { ["serverIP"] = "10.0.0.9" });
                Check(!store.Store(deltaRow), "store without regionHandle and Token answers false");
                Check(store.Get(delta, UUID.Zero) == null, "the refused row was not written");

                var epsilonRow = Row(epsilon, "Epsilon Region", 4200, 4200, 256, 256, scope,
                    Fields("4398046521600", 1025));
                Check(store.Store(epsilonRow), "store epsilon");
                Check(store.Get(epsilon, UUID.Zero) != null, "a zero scope reads every row");
                Check(store.Get(epsilon, scope) != null, "the row's own scope reads it");
                Check(store.Get(alpha, scope) == null, "another scope does not read alpha");

                var zetaRow = Row(zeta, "Zeta Region", 4200, 5400, 256, 256, UUID.Zero,
                    Fields("4398046525824", 0));
                Check(store.Store(zetaRow), "store zeta");
                Check(store.Delete(zeta), "delete zeta");
                Check(!store.Delete(zeta), "delete zeta again");

                Check(store.Store(Row(pct, "50%off", 8000, 4200, 256, 256, UUID.Zero,
                    Fields("4398046530048", 0))), "store pct");
                Check(store.Store(Row(underscore, "AlphaXRegion", 8000, 4600, 256, 256, UUID.Zero,
                    Fields("4398046534272", 0))), "store underscore");
                Check(store.Store(Row(wide, "Wide Region", 1200, 6000, 4000, 256, UUID.Zero,
                    Fields("4398046538496", 512))), "store wide");

                // The pattern is bound as it arrives, escaped by EscapeForLike,
                // and the statement names the backslash as its escape.
                Check(Names(store.Get(Util.EscapeForLike("50%off"), UUID.Zero)) == "50%off",
                    "an escaped percent matches the literal");
                Check(Names(store.Get("Alpha_Region", UUID.Zero)) == "Alpha Region,AlphaXRegion",
                    "an unescaped underscore is a wildcard");
                var literal = store.Get(Util.EscapeForLike("Alpha_Region"), UUID.Zero);
                Check(literal.Count == 0, "an escaped underscore matches nothing");
                // A percent is a wildcard here, and "AlphaXRegion" also holds
                // the word alpha, so the pattern names the whole region name.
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
                Check(read.Data["regionRecvKey"] == null, "a NULL cell reads as null");
                Check(read.Data["originUUID"] == null, "an omitted cell reads as null");
                Check((string)read.Data["serverPort"] == "8002", "an integer cell reads as text");
                Check((string)read.Data["regionHandle"] == "4398046513152", "regionHandle reads back");
                Check(read.Data.Count == 33, "the field map holds the other 33 columns");
                break;

            case "read-rust":
                var one = store.Get(Id(10), UUID.Zero);
                Check(one != null, "Rust wrote rust-one");
                Check(one!.RegionName == "Rust One", "Rust wrote the name");
                Check(one.posX == 7000 && one.posY == 4200 && one.sizeX == 256 && one.sizeY == 256,
                    "Rust wrote the position");
                Check(one.ScopeID == UUID.Zero, "Rust wrote a zero scope");
                Check(one.Data["serverPort"] as string == "8004", "Rust wrote a field");
                Check(one.Data["regionRecvKey"] == null, "Rust left a cell NULL");
                Check((string)one.Data["Token"] == "token-rust-one", "Rust wrote Token");

                var two = store.Get(Id(11), UUID.Zero);
                Check(two != null && two.RegionName.Length == 128, "Rust's long name is stored whole");
                Check(two!.RegionName == new string('R', 128), "the column holds 128 characters");

                Check(Names(store.Get("rust%", UUID.Zero)) == "Rust One",
                    "a Rust row answers a name search");
                var rustAt = store.Get(7100, 4250, UUID.Zero);
                Check(rustAt != null && rustAt.RegionID == Id(10), "a Rust row answers GetAt");
                var rustRange = store.Get(6900, 4100, 7200, 4700, UUID.Zero);
                Check(rustRange.Count == 2, "GetRange sees both Rust rows");
                var online = store.GetOnlineRegions(UUID.Zero);
                Check(online.Count == 3, "the flag list holds the Rust row and the bad-uuid row");
                Check(online.Any(r => r.RegionID == Id(10)), "a Rust row answers a flag list");
                // The row written behind the provider's back whose uuid cell is
                // garbage. RunCommand reads the cell through DBGuid.FromDB, and
                // UUID.TryParse rejecting a string answers UUID.Zero (DBGuids.cs
                // 49-53), so the row stays in the list with a zero id instead of
                // refusing the whole lookup.
                var broken = online.Find(r => r.RegionName == "Broken Region");
                Check(broken != null && broken.RegionID == UUID.Zero,
                    "a bad uuid reads as zero on the pin");
                Check(store.GetSpecific("Broken Region", UUID.Zero)?.RegionID == UUID.Zero,
                    "the name search answers the bad-uuid row on the pin");
                // A 32-hex compact id in upper case: UUID.TryParse accepts it, so
                // this row reads with its real id, not zero.
                var compact = store.GetSpecific("Compact Region", UUID.Zero);
                Check(compact != null
                      && compact.RegionID == UUID.Parse("6ba7b810-9dad-11d1-80b4-00c04fd430c8"),
                    "a compact upper-case uuid reads with its real id on the pin");
                // The same compact id behind a tab. UUID.TryParse pads with ASCII
                // spaces only, so this cell fails like the garbage one.
                var tabbed = store.GetSpecific("Tabbed Region", UUID.Zero);
                Check(tabbed != null && tabbed.RegionID == UUID.Zero,
                    "a tab does not pad a uuid on the pin");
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
                // Written behind the provider's back with a ScopeID cell that
                // is not a uuid. The column is char(36), so the connector
                // parses the cell as a Guid and a malformed one throws
                // (measured against MySqlConnector 2.6.2, the package the pin
                // resolves): the whole lookup is refused, the way a NULL
                // position is above. Ferroan's identifier reads the cell as a
                // string and refuses it the same way; the Rust side asserts
                // that after this phase.
                string badScope = null;
                try
                {
                    store.Get(Id(17), UUID.Zero);
                }
                catch (FormatException e)
                {
                    badScope = e.GetType().Name;
                }
                Check(badScope == "FormatException", "a malformed ScopeID throws on the pin");
                // The caller's map still carried the nine reserved keys; the
                // pinned Store removes them, so the row holds the other 33.
                var reserved = store.Get(Id(14), UUID.Zero);
                Check(reserved != null && reserved.Data.Count == 33,
                    "the reserved keys never reached the row");
                Check(reserved!.RegionName == "Reserved", "the row reads the name it was stored under");
                // Rust wrote this one under a scope. Get adds `and ScopeID = ?scopeID`
                // only when the scope it is asked for is not zero, so a zero scope
                // reads no clause. The same uuid under another scope matches no row in
                // the update (321–322), the insert collides with the primary key on
                // `uuid`, and Store answers false.
                var scopedRow = store.Get(Id(15), scope);
                Check(scopedRow != null && scopedRow.RegionName == "Scoped Region",
                    "Rust wrote a row under a scope");
                Check(scopedRow != null && scopedRow.ScopeID == scope, "the row carries that scope");
                Check(store.Get(Id(15), UUID.Zero) != null, "a zero scope reads no ScopeID clause");
                // The by-UUID read carries the clause for a scope that is not
                // zero (147, 150–151), so the row answers under its own scope
                // and under the zero one and under no other: a second non-zero
                // scope reads nothing here, as it does on the Rust side.
                Check(store.Get(Id(15), Id(16)) == null,
                    "another non-zero scope does not read the row");
                Check(!store.Store(Row(Id(15), "Scoped Region", 8000, 5000, 256, 256, Id(16),
                                          Fields("4398046542720", 0))),
                    "a re-store under another scope answers false");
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