// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// Records the Pin10 Null regions provider: every IRegionData operation the
// regions store serves, over three instances, in the order the Rust test
// replays. Each step carries its arguments so a wrong implementation cannot
// answer the same file.

using System.Globalization;
using System.Text.Json;
using OpenMetaverse;
using OpenSim.Data;
using OpenSim.Data.Null;

static class NullCases
{
    public static int Run(string action, string directory, string revision)
    {
        // The provider lower-cases names with the process culture.
        CultureInfo.CurrentCulture = CultureInfo.InvariantCulture;

        UUID Id(int suffix) => UUID.Parse($"bbbbbbbb-bbbb-4000-8000-{suffix:x12}");
        var alpha = Id(1);
        var beta = Id(2);
        var gamma = Id(3);
        var scope = Id(4);
        var far = Id(5);
        var pct = Id(6);
        var noflags = Id(13);

        var steps = new List<object>();
        void Step(int instance, string op, object input, object result) =>
            steps.Add(new { instance, op, input, result });

        void Call(int instance, string op, object input, Func<object> call)
        {
            try
            {
                Step(instance, op, input, call());
            }
            catch (Exception e)
            {
                Step(instance, op, input, new { error = e.GetType().Name });
            }
        }

        RegionData New(UUID id, string name, int x, int y, int sizeX, int sizeY, UUID scopeId,
                       params (string, string)[] fields)
        {
            var data = new Dictionary<string, object>();
            foreach (var (key, value) in fields)
                data[key] = value;
            return new RegionData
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
        }

        // The "!static" instance comes first, so no process Instance exists yet
        // and NullRegionData.cs:288 dereferences a null one.
        var local = new NullRegionData("!static", "regions");
        Call(0, "flags-before-instance", Scope("DefaultRegion"),
            () => local.GetDefaultRegions(UUID.Zero).Select(Row).ToArray());

        var shared = new NullRegionData("", "regions");
        var second = new NullRegionData("", "regions");

        // A local instance keeps its own map, so the shared provider cannot see
        // what it stores.
        var localRow = New(gamma, "Local Only", 4200, 4200, 256, 256, UUID.Zero,
            ("Token", "token-local"));
        Call(0, "store", Row(localRow), () => local.Store(localRow));
        Call(0, "get-id", Ids(gamma), () => Row(local.Get(gamma, UUID.Zero)));
        Call(1, "get-id", Ids(gamma), () => Row(shared.Get(gamma, UUID.Zero)));

        // Now the process Instance exists. The local instance's flag lists hand
        // over to it, because NullRegionData.cs:286-289 tests `Instance != this`
        // with no m_useStaticInstance guard, while its other operations still
        // use its own map.
        Call(0, "flags-after-instance", Scope("DefaultRegion"),
            () => local.GetDefaultRegions(UUID.Zero).Select(Row).ToArray());
        Call(0, "get-id-after-instance", Ids(gamma),
            () => Row(local.Get(gamma, UUID.Zero)));

        var alphaRow = New(alpha, "Alpha Region", 4200, 4200, 256, 256, UUID.Zero,
            ("Token", "token-alpha"), ("flags", "5"), ("serverIP", "10.0.0.1"),
            ("serverPort", "8002"));
        Call(1, "store", Row(alphaRow), () => shared.Store(alphaRow));

        // The second instance built without "!static" delegates to the first.
        Call(2, "get-id", Ids(alpha), () => Row(second.Get(alpha, UUID.Zero)));

        // The scope is not read: a row stored under one scope answers under another.
        Call(1, "get-id-other-scope", Ids(alpha, scope), () => Row(shared.Get(alpha, scope)));

        // Null keeps the caller's object, so a change made after the store is
        // visible to the next read. The step records the change, not the row.
        alphaRow.posX = 4300;
        alphaRow.Data["serverPort"] = "8003";
        Step(1, "change-held", Held(alpha, 4300, "8003"), null);
        Call(1, "get-id-held", Ids(alpha), () => Row(shared.Get(alpha, UUID.Zero)));
        alphaRow.posX = 4200;
        alphaRow.Data["serverPort"] = "8002";
        Step(1, "change-held", Held(alpha, 4200, "8002"), null);

        // Null truncates nothing: 200 characters stay 200.
        var longName = new string('L', 200);
        var betaRow = New(beta, longName, 4600, 4200, 256, 256, UUID.Zero,
            ("Token", "token-beta"), ("flags", "2"));
        Call(1, "store-long", Row(betaRow), () => shared.Store(betaRow));
        Call(1, "get-long", Ids(beta), () => Row(shared.Get(beta, UUID.Zero)));

        // A name with a percent sign, so the escape rules are observable.
        var pctRow = New(pct, "Alpha%Zone", 8000, 4200, 256, 256, UUID.Zero,
            ("Token", "token-pct"), ("flags", "1536"));
        Call(1, "store-percent", Row(pctRow), () => shared.Store(pctRow));

        // A position search ignores the scope and takes the first containing row.
        Call(1, "get-at-inside", Point(4250, 4250, UUID.Zero),
            () => Row(shared.Get(4250, 4250, UUID.Zero)));
        Call(1, "get-at-other-scope", Point(4250, 4250, scope),
            () => Row(shared.Get(4250, 4250, scope)));
        Call(1, "get-at-outside", Point(9000, 9000, UUID.Zero),
            () => Row(shared.Get(9000, 9000, UUID.Zero)));

        // A box search answers an empty list where nothing matched.
        Call(1, "get-range-hit", Box(4100, 4100, 4300, 4300, UUID.Zero),
            () => shared.Get(4100, 4100, 4300, 4300, UUID.Zero).Select(Row).ToArray());
        Call(1, "get-range-miss", Box(9000, 9000, 9100, 9100, UUID.Zero),
            () => shared.Get(9000, 9000, 9100, 9100, UUID.Zero).Select(Row).ToArray());

        // A name search answers null where nothing matched. A leading percent
        // makes it an endswith test and a trailing one a startswith test, and a
        // backslash keeps the character after it literal.
        Call(1, "get-name-exact", Pattern("Alpha Region"), () => Names(shared, "Alpha Region"));
        Call(1, "get-name-folded", Pattern("alpha REGION"), () => Names(shared, "alpha REGION"));
        Call(1, "get-name-contains", Pattern("%pha Reg%"), () => Names(shared, "%pha Reg%"));
        Call(1, "get-name-prefix", Pattern("Alpha%"), () => Names(shared, "Alpha%"));
        Call(1, "get-name-suffix", Pattern("%Region"), () => Names(shared, "%Region"));
        Call(1, "get-name-percent", Pattern("alpha%"), () => Names(shared, "alpha%"));
        Call(1, "get-name-escaped", Pattern(@"alpha\%"), () => Names(shared, @"alpha\%"));
        Call(1, "get-name-miss", Pattern("%nothing%"), () => Names(shared, "%nothing%"));
        Call(1, "get-name-scoped", PatternScoped("%Region", scope),
            () => shared.Get("%Region", scope)?.Select(Row).ToArray());

        // GetSpecific compares case-insensitively and ignores the scope.
        Call(1, "get-specific-folded", Specific("ALPHA REGION"),
            () => Row(shared.GetSpecific("ALPHA REGION", UUID.Zero)));
        Call(1, "get-specific-miss", Specific("No Such Region"),
            () => Row(shared.GetSpecific("No Such Region", UUID.Zero)));

        var noflagsRow = New(noflags, "No Flags", 8000, 4600, 256, 256, UUID.Zero,
            ("Token", "token-noflags"));

        // The five flag lists.
        Call(1, "default-regions", Scope("DefaultRegion"),
            () => shared.GetDefaultRegions(UUID.Zero).Select(Row).ToArray());
        Call(1, "default-hypergrid-regions", Scope("DefaultHgRegion"),
            () => shared.GetDefaultHypergridRegions(UUID.Zero).Select(Row).ToArray());
        Call(1, "fallback-regions", Scope("FallbackRegion"),
            () => shared.GetFallbackRegions(UUID.Zero).Select(Row).ToArray());
        Call(1, "hyperlinks", Scope("Hyperlink"),
            () => shared.GetHyperlinks(UUID.Zero).Select(Row).ToArray());
        Call(1, "online-regions", Scope("RegionOnline"),
            () => shared.GetOnlineRegions(UUID.Zero).Select(Row).ToArray());

        // A row with no flags cell is in no list, and delete answers whether the
        // key was there.
        var farRow = New(far, "Far Region", 8000, 8000, 256, 256, scope,
            ("Token", "token-far"), ("flags", "1"));
        Call(1, "store-scoped", Row(farRow), () => shared.Store(farRow));
        Call(1, "default-regions-scoped", ScopeScoped("DefaultRegion", scope),
            () => shared.GetDefaultRegions(scope).Select(Row).ToArray());
        Call(1, "delete-miss", new { id = Id(9).ToString() }, () => shared.Delete(Id(9)));
        Call(1, "delete-hit", new { id = far.ToString() }, () => shared.Delete(far));
        Call(1, "get-after-delete", Ids(far), () => Row(shared.Get(far, UUID.Zero)));

        // NullRegionData.cs 297 reads r.Data["flags"] with no guard, so one row
        // without the cell throws for the whole list. Ferroan reads it as the
        // column default and records the difference; see docs/found/Q29a.md.
        Call(1, "store-noflags", Row(noflagsRow), () => shared.Store(noflagsRow));
        Call(1, "online-regions-without-cell", Scope("RegionOnline"),
            () => shared.GetOnlineRegions(UUID.Zero).Select(Row).ToArray());

        // The free-slot half of the Dictionary order: delete a middle row and
        // store another, and the enumeration answers the new row in the slot
        // the removal freed, not at the end, which an appending map cannot
        // answer. A name search reads no flags cell, so the row without one is
        // in the list, and "%" matches every name.
        var deltaRow = New(Id(14), "Delta", 8000, 5000, 256, 256, UUID.Zero,
            ("Token", "token-delta"), ("flags", "0"));
        Call(1, "delete-middle", new { id = beta.ToString() }, () => shared.Delete(beta));
        Call(1, "store-after-delete", Row(deltaRow), () => shared.Store(deltaRow));
        Call(1, "get-name-after-reuse", Pattern("%"), () => Names(shared, "%"));

        // The value form of the same unguarded read at NullRegionData.cs 297:
        // a cell that is present but not an integer throws FormatException for
        // the whole list, as the missing cell threw KeyNotFoundException. The
        // row without a cell is deleted first, so the recorded exception is the
        // value form's and not the missing cell's. Ferroan folds the cell to
        // the column default; D161 records the difference.
        Call(1, "delete-noflags", new { id = noflags.ToString() }, () => shared.Delete(noflags));
        var badflags = Id(15);
        var badflagsRow = New(badflags, "Bad Flags", 8000, 5400, 256, 256, UUID.Zero,
            ("Token", "token-badflags"), ("flags", "abc"));
        Call(1, "store-badflags", Row(badflagsRow), () => shared.Store(badflagsRow));
        Call(1, "online-regions-bad-value", Scope("RegionOnline"),
            () => shared.GetOnlineRegions(UUID.Zero).Select(Row).ToArray());

        // The remaining cell shapes, so the recording carries the pin's own
        // answer for each and a later regeneration re-derives them: the
        // padded, negative and null cells convert — the lists below record
        // what they answer — and the two out-of-range cells throw
        // OverflowException. Each throwing row is deleted before the next is
        // stored, so the recorded exception is that row's and not the
        // previous row's; the convertible rows stay, because they never
        // throw. Ferroan folds and masks as D161 records.
        Call(1, "delete-badflags", new { id = badflags.ToString() }, () => shared.Delete(badflags));
        var padRow = New(Id(16), "Pad Flags", 8000, 5600, 256, 256, UUID.Zero,
            ("Token", "token-pad"), ("flags", " 5 "));
        var negRow = New(Id(17), "Neg Flags", 8000, 5800, 256, 256, UUID.Zero,
            ("Token", "token-neg"), ("flags", "-5"));
        var nullRow = New(Id(18), "Null Flags", 8000, 6000, 256, 256, UUID.Zero,
            ("Token", "token-null"), ("flags", (string)null));
        Call(1, "store-pad", Row(padRow), () => shared.Store(padRow));
        Call(1, "store-neg", Row(negRow), () => shared.Store(negRow));
        Call(1, "store-null", Row(nullRow), () => shared.Store(nullRow));
        Call(1, "default-regions-mixed", Scope("DefaultRegion"),
            () => shared.GetDefaultRegions(UUID.Zero).Select(Row).ToArray());
        Call(1, "online-regions-mixed", Scope("RegionOnline"),
            () => shared.GetOnlineRegions(UUID.Zero).Select(Row).ToArray());
        var big = Id(19);
        var bigRow = New(big, "Big Flags", 8000, 6200, 256, 256, UUID.Zero,
            ("Token", "token-big"), ("flags", "4294967300"));
        Call(1, "store-big", Row(bigRow), () => shared.Store(bigRow));
        Call(1, "online-regions-big", Scope("RegionOnline"),
            () => shared.GetOnlineRegions(UUID.Zero).Select(Row).ToArray());
        Call(1, "delete-big", new { id = big.ToString() }, () => shared.Delete(big));
        var huge = Id(20);
        var hugeRow = New(huge, "Huge Flags", 8000, 6400, 256, 256, UUID.Zero,
            ("Token", "token-huge"), ("flags", "99999999999999999999999"));
        Call(1, "store-huge", Row(hugeRow), () => shared.Store(hugeRow));
        Call(1, "online-regions-huge", Scope("RegionOnline"),
            () => shared.GetOnlineRegions(UUID.Zero).Select(Row).ToArray());
        Call(1, "delete-huge", new { id = huge.ToString() }, () => shared.Delete(huge));

        string json = JsonSerializer.Serialize(new { revision, steps },
            new JsonSerializerOptions { WriteIndented = true, NewLine = "\n" }) + "\n";
        string path = Path.Combine(directory, "null.json");
        if (action == "generate")
        {
            Directory.CreateDirectory(directory);
            File.WriteAllText(path, json);
        }
        else if (File.ReadAllText(path) != json)
        {
            Console.Error.WriteLine("Grid fixture differs");
            return 1;
        }
        return 0;
    }

    /// A name search answers null on no match, so the recording keeps the
    /// difference between null and an empty list.
    static object[] Names(NullRegionData store, string pattern) =>
        store.Get(pattern, UUID.Zero)?.Select(Row).ToArray();

    static object Ids(UUID id) => new { id = id.ToString(), scope = UUID.Zero.ToString() };

    static object Specific(string name) => new { name, scope = UUID.Zero.ToString() };

    static object Held(UUID id, int posX, string serverPort) =>
        new { id = id.ToString(), pos_x = posX, server_port = serverPort };

    static object Ids(UUID id, UUID scope) => new { id = id.ToString(), scope = scope.ToString() };

    static object Point(int x, int y, UUID scope) =>
        new { x, y, scope = scope.ToString() };

    static object Box(int x0, int y0, int x1, int y1, UUID scope) =>
        new { x0, y0, x1, y1, scope = scope.ToString() };

    static object Pattern(string pattern) =>
        new { pattern, scope = UUID.Zero.ToString() };

    static object PatternScoped(string pattern, UUID scope) =>
        new { pattern, scope = scope.ToString() };

    static object Scope(string flag) => new { flag, scope = UUID.Zero.ToString() };

    static object ScopeScoped(string flag, UUID scope) =>
        new { flag, scope = scope.ToString() };

    static object Row(RegionData row) =>
        row == null
            ? null
            : new
            {
                id = row.RegionID.ToString(),
                scope = row.ScopeID.ToString(),
                name = row.RegionName,
                x = row.posX,
                y = row.posY,
                sizeX = row.sizeX,
                sizeY = row.sizeY,
                coordX = row.coordX,
                coordY = row.coordY,
                // A copy: the serializer runs after every step, and the caller
                // changes a stored row in the middle of the sequence.
                data = new Dictionary<string, object>(row.Data),
            };
}