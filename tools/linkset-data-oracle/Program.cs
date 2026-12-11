// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// The pinned linkset data store (Q600, Q601). This file is new Ferroan code: it
// compiles the pin's own LinksetData.cs, LoggerProvider.cs and DeferredLogger.cs
// and drives them, and copies nothing from that checkout into this repository.

using System.Collections.Generic;
using System.Diagnostics;
using System.Globalization;
using System.Linq;
using System.Reflection;
using System.Text.Json;
using System.Text.Json.Serialization;
using OpenSim.Region.Framework.Scenes;

/// <summary>
/// The pinned <c>LinksetData</c> store: <c>AddOrUpdateLinksetDataKey</c> 127–158,
/// <c>LinksetDataOverLimit</c> 307–313, <c>ReadLinksetData</c> 364–378,
/// <c>LinksetDataAccountingDelta</c> 385–392, <c>CheckPassword</c> 417–422 and
/// <c>GetCost</c> 440–461 at Pin10 <c>7dbaf74dd6</c> — the same bytes as Pin9
/// <c>41f18f983b</c>, git blob <c>bedc85c3254ec682bd6e33be4df4ac9dd3a53da3</c> —
/// and, since Q601, <c>Clear</c> 42–50, <c>DeleteLinksetDataKey</c> 170–195,
/// <c>FindLinksetDataKeys</c> 205–221, <c>GetLinksetDataSubList</c> 229–243,
/// <c>LinksetDataCountMatches</c> 250–268 and <c>LinksetDataMultiDelete</c>
/// 270–305.
/// </summary>
/// <remarks>
/// <para>
/// Every case is a list of steps, and every step records what the pin returned
/// and what the byte account read after it, so the recording keeps each
/// return value rather than a total. The steps are recorded with the results
/// and <c>crates/ferroan-scene/src/linkset_store.rs</c> replays them, which is
/// what makes a wrong order of the pin's four tests visible: the full-store
/// test runs before the blank-key test and before an update's old cost is
/// removed, the stored password is tested before the value is compared, and an
/// unchanged value returns 2 without storing the new password.
/// </para>
/// <para>
/// A step whose call threw records the exception's type name under <c>error</c>
/// and its text under <c>message</c>, and no answer at all. Which of the two a
/// negative <c>start</c> raises is one of Q601's claims, so the recording keeps
/// whichever the pin does rather than assuming one; what it holds is measured in
/// <c>docs/found/Q601.md</c>. The three pattern methods build
/// <c>new Regex(pattern, RegexOptions.CultureInvariant)</c> at 208, 257 and 280
/// with no match timeout, and the recording keeps that unbounded match: section 5
/// item 15 of the Phase 5 plan, decided by the maintainer on 10 December 2026,
/// has Ferroan bound it under <c>linkset.pattern-match-timeout</c>, and no case
/// here can show that bound firing, because a case that fired it would be a case
/// the pin never answers.
/// </para>
/// <para>
/// Two things the recording cannot decide are recorded rather than hidden. The
/// key order of the serialized document is the order of the pin's
/// <c>SortedList&lt;string, LinksetDataEntry&gt;</c>, whose comparer is
/// <c>Comparer&lt;string&gt;.Default</c> and therefore culture-sensitive; the
/// <c>order</c> step records it under the culture this process runs, and the
/// top-level <c>culture</c> field names it. And the blob of a full store is
/// 131 KiB, so its <c>json-length</c> step records the length instead of the
/// text; the length does not depend on the key order.
/// </para>
/// </remarks>
static class Program
{
    const string Fixture = "cases.json";

    /// <summary>One recorded step. Null fields are left out of the fixture.</summary>
    sealed class Step
    {
        [JsonPropertyName("op")]
        public string Op { get; set; }
        [JsonPropertyName("key")]
        public string Key { get; set; }
        [JsonPropertyName("value")]
        public string Value { get; set; }
        [JsonPropertyName("pass")]
        public string Pass { get; set; }
        [JsonPropertyName("password")]
        public string Password { get; set; }
        [JsonPropertyName("text")]
        public string Text { get; set; }
        [JsonPropertyName("prefix")]
        public string Prefix { get; set; }
        [JsonPropertyName("count")]
        public int? Count { get; set; }
        [JsonPropertyName("start")]
        public int? Start { get; set; }
        [JsonPropertyName("pattern")]
        public string Pattern { get; set; }
        [JsonPropertyName("bytes")]
        public int? Bytes { get; set; }
        [JsonPropertyName("char")]
        public string Char { get; set; }
    }

    static int Main(string[] args)
    {
        // The pin's SortedList orders its keys with Comparer<string>.Default,
        // which is the process culture, and the fixture records both that order
        // and the culture's name. Pinned to the invariant culture, as
        // tools/estate-oracle and tools/avatar-oracle pin it, so a runner on
        // another locale verifies the same bytes this file was recorded with
        // instead of failing on a culture it never saw.
        CultureInfo.CurrentCulture = CultureInfo.InvariantCulture;
        CultureInfo.CurrentUICulture = CultureInfo.InvariantCulture;
        CultureInfo.DefaultThreadCurrentCulture = CultureInfo.InvariantCulture;
        CultureInfo.DefaultThreadCurrentUICulture = CultureInfo.InvariantCulture;

        if (args.Length != 4 || args[0] is not ("generate" or "verify") || args[2] != "--revision"
            || args[3].Length != 40 || !args[3].All(Uri.IsHexDigit))
        {
            Console.Error.WriteLine("usage: LinksetDataOracle generate|verify <directory> --revision <40 hex>");
            return 2;
        }

        // The fixture is labelled with the revision it was recorded at and
        // built from the sources the reference root names, so the two are bound
        // here rather than trusted: the argument has to be the pin
        // docs/REFERENCES.md records, and that pin has to be the HEAD of the
        // checkout the assembly was compiled against. The xtask runner passes
        // both from the task's own clone; a manual run with FERROAN_REF naming
        // another checkout fails here instead of writing cases.json under a
        // revision it was not built at.
        string mismatch = ReferenceMismatch(args[3]);
        if (mismatch != null)
        {
            Console.Error.WriteLine("linkset-data: " + mismatch);
            return 2;
        }

        string path = Path.GetFullPath(Path.Combine(args[1], Fixture));
        string json = JsonSerializer.Serialize(Build(args[3]), Options()).ReplaceLineEndings("\n") + "\n";

        if (args[0] == "generate")
        {
            Directory.CreateDirectory(Path.GetDirectoryName(path)!);
            File.WriteAllText(path, json);
            Console.WriteLine($"linkset-data: wrote {path}");
            return 0;
        }

        if (!File.Exists(path))
        {
            Console.Error.WriteLine($"linkset-data: missing {path}");
            return 1;
        }
        if (File.ReadAllText(path) != json)
        {
            Console.Error.WriteLine("linkset-data: fixture does not match the pinned store");
            return 1;
        }
        Console.WriteLine("linkset-data: fixture matches");
        return 0;
    }

    static JsonSerializerOptions Options() =>
        new()
        {
            WriteIndented = true,
            DefaultIgnoreCondition = JsonIgnoreCondition.WhenWritingNull,
        };

    // ------------------------------------------------------------- the fixture

    static SortedDictionary<string, object> Build(string revision)
    {
        var cases = new List<SortedDictionary<string, object>>();
        foreach ((string name, List<Step> steps) in Cases())
        {
            cases.Add(new SortedDictionary<string, object>
            {
                ["name"] = name,
                ["steps"] = steps,
                ["log"] = Run(steps),
            });
        }
        return new SortedDictionary<string, object>
        {
            ["revision"] = revision,
            // The key order of the pin's SortedList is this process's culture,
            // so the fixture names it rather than assuming one.
            ["culture"] = CultureInfo.CurrentCulture.Name,
            ["globalization"] = GlobalizationMode(),
            ["linksetdata-max"] = LinksetData.LINKSETDATA_MAX,
            ["cases"] = cases,
        };
    }

    static string GlobalizationMode()
    {
        try
        {
            _ = new CultureInfo("en-US");
            return "full";
        }
        catch (Exception)
        {
            return "invariant";
        }
    }

    /// <summary>
    /// The cases, in the order the recording runs them. Each is a fresh store
    /// unless a case says otherwise, so no case depends on another.
    /// </summary>
    static IEnumerable<(string Name, List<Step> Steps)> Cases()
    {
        // A fresh store, serialized before anything is written: the pin answers
        // null, and the account is whole.
        yield return ("empty-store",
        [
            S("json"),
            S("json-length"),
            S("json-reload"),
            S("over-limit"),
            W("k", "v", ""),
            S("json"),
        ]);

        yield return ("new-key",
        [
            W("alpha", "one", ""),
            S("over-limit"),
            R("alpha", ""),
            R("alpha", "not-the-password"),
            S("json"),
            S("order"),
        ]);

        yield return ("blank-key",
        [
            W("", "v", ""),
            W(" ", "v", ""),
            W("\t\n", "v", ""),
            W("\u00a0", "v", ""),
            W("\u2003\u3000", "v", ""),
            W("\u000b", "v", ""),
            W("\u001c", "v", ""),
            C("\u001c", "v", ""),
            C("k", "\u001c", ""),
            W("k ", "v", ""),
            W("k\u200b", "v", ""),
            S("over-limit"),
            S("json"),
        ]);

        yield return ("unchanged-value",
        [
            W("k", "v", "p"),
            W("k", "v", "p"),
            R("k", "p"),
            R("k", ""),
            W("k", "v", ""),
            W("k", "w", "p"),
            R("k", "p"),
            R("k", ""),
            S("json"),
        ]);

        yield return ("bad-password",
        [
            W("secret", "value", "pass"),
            W("secret", "value", "wrong"),
            W("secret", "other", "wrong"),
            R("secret", ""),
            R("secret", "wrong"),
            R("secret", "pass"),
            S("over-limit"),
            S("json"),
        ]);

        yield return ("password-change",
        [
            W("k", "v", ""),
            S("over-limit"),
            W("k", "v2", new string('a', 40)),
            S("over-limit"),
            R("k", ""),
            R("k", new string('a', 40)),
            W("k", "v3", "other"),
            W("k", "v2", new string('a', 40)),
            R("k", new string('a', 40)),
            S("json"),
        ]);

        yield return ("empty-stored-password",
        [
            W("open", "v", ""),
            C("open", "v", ""),
            C("open", "v", "p"),
            R("open", ""),
            R("open", "anything"),
            P("", ""),
            P("", "x"),
            P("p", ""),
            P("p", "p"),
            P("p", "P"),
            P("p", "p "),
            S("json"),
        ]);

        yield return ("cost",
        [
            C("", "v", ""),
            C(" ", "v", ""),
            C("\t", "v", ""),
            C("\u00a0", "v", ""),
            C("k", "", ""),
            C("k", " ", ""),
            C("k", "\u00a0", ""),
            C("k", "v", ""),
            C("k", "v", "p"),
            C("k", "v", new string('p', 31)),
            C("k", "v", new string('p', 32)),
            C("k", "v", new string('p', 33)),
            C("k", "v", new string('p', 40)),
            C("k", "v", " "),
            C("k", "v", "\u00a0"),
            C("\u00e9", "\u65e5\u672c\u8a9e", ""),
            C("k", "\u00e9", ""),
            C("k", "v", "\u00e9"),
            C("k", "\u00e9", "\u00e9"),
            C("\U0001F98A", "\U0001F98A", ""),
            C("k", "v", new string('p', 32) + "\u00e9"),
        ]);

        yield return ("read-missing",
        [
            R("nope", ""),
            W("a", "1", ""),
            R("nope", ""),
            R("a", ""),
            S("over-limit"),
        ]);

        yield return ("empty-value",
        [
            W("a", "", ""),
            S("over-limit"),
            R("a", ""),
            W("a", "", ""),
            W("a", " ", ""),
            S("over-limit"),
            R("a", ""),
            S("json"),
        ]);

        yield return ("escaping",
        [
            W("esc", "a\"b\\c<d>&e'f`g+h", "p\"q\\r"),
            S("json"),
            E("a\"b\\c<d>&e'f`g+h"),
            E("\b\t\n\f\r"),
            E("\u0000\u0001\u000B\u001F\u007F"),
            E("\u0080\u00A0\u00E9\u65E5"),
            E("\uD83E\uDD8A\u3000\uFF61"),
            E("\u200B\u200D\uFEFF"),
        ]);

        yield return ("escaping-key",
        [
            W("esc\u0001\u007F\u00e9", "v", "p\u0022q"),
            S("json"),
        ]);

        // One byte free: the pin tests the account before it charges, so the
        // next write is stored and carries BytesUsed past the maximum.
        yield return ("one-byte-free",
        [
            F("b", 1, 131_069, "x", ""),
            S("over-limit"),
            W("z", "v", ""),
            S("over-limit"),
            W("b0", "s", ""),
            L("b0", ""),
            W("", "v", ""),
            S("json-length"),
            S("json-reload"),
        ]);

        // The whole store, filled past the maximum: TB224, section 5 item 6.
        yield return ("full-store",
        [
            F("k", 140, 1_000, "x", ""),
            S("over-limit"),
            W("k0", "s", ""),
            L("k0", ""),
            W("", "v", ""),
            R("k139", ""),
            S("json-length"),
            S("json-reload"),
        ]);

        // Keys whose ordinal and cultural orders differ, so the recorded order
        // is the pin's and not an assumption.
        yield return ("key-order",
        [
            W("zeta", "1", ""),
            W("Alpha", "2", "p"),
            W("beta", "", ""),
            W("é", "3", ""),
            W("K0", "4", ""),
            W("k0", "5", ""),
            W("a-b", "6", ""),
            W("a_b", "7", ""),
            S("order"),
            S("json"),
            S("over-limit"),
        ]);

        // Q601: DeleteLinksetDataKey 170–195. The blank-key test runs before the
        // lock and before the empty-store test, so it answers -1 either way; the
        // password is tested after the lookup, so a missing key answers -1 and a
        // present one answers 1. An unprotected key is deleted by any pass,
        // because CheckPassword 417–422 is true whenever the stored password is
        // empty.
        yield return ("delete-key",
        [
            D("alpha", ""),
            W("alpha", "1", ""),
            W("beta", "2", "pw"),
            W("gamma", "", ""),
            W("delta", "4", ""),
            D("", ""),
            D("   ", ""),
            D("\t\n", ""),
            D("epsilon", ""),
            D("beta", ""),
            D("beta", "wrong"),
            D("beta", "pw"),
            D("alpha", "anything"),
            D("gamma", ""),
            S("over-limit"),
            S("json"),
            D("delta", ""),
            S("over-limit"),
            S("json"),
            D("delta", ""),
        ]);

        // Q601: GetLinksetDataSubList 229–243, FindLinksetDataKeys 205–221 and
        // LinksetDataCountMatches 250–268 over the same eight keys as
        // key-order, whose cultural and ordinal orders differ, so the recorded
        // arrays are the pin's and not an assumption. Only whole-list steps are
        // here: a window picks keys by position, and the two orders put a
        // different key at the same position, so `find-window` below carries the
        // windows over a key set whose two orders agree.
        yield return ("find-and-list",
        [
            W("zeta", "1", ""),
            W("Alpha", "2", ""),
            W("beta", "3", ""),
            W("é", "4", ""),
            W("K0", "5", ""),
            W("k0", "6", ""),
            W("a-b", "7", ""),
            W("a_b", "8", ""),
            SL(0, 0),
            SL(0, -1),
            SL(10, 2),
            FK("a", 0, 0),
            FK("^a", 0, 0),
            FK("^A", 0, 0),
            FK(".", 0, 0),
            FK("[ab]", 0, 0),
            FK("eta", 0, 0),
            FK("(bad", 0, 0),
            FK("[", 0, 0),
            CM("a"),
            CM("^A"),
            CM("."),
            CM("eta"),
            CM("(bad"),
            S("order"),
        ]);

        // Q601: the same three calls over five lowercase keys, whose cultural
        // and ordinal orders the recording shows to be one order. A window
        // therefore compares exactly here rather than as a set: `start` and
        // `count` pick by position, and a position means two different keys
        // under two orders. A negative `start` is what the row claims throws
        // from `Skip`; the recording holds whatever the pin does.
        yield return ("find-window",
        [
            W("alpha", "1", ""),
            W("beta", "2", ""),
            W("gamma", "3", ""),
            W("delta", "4", ""),
            W("zeta", "5", ""),
            SL(0, 0),
            SL(0, 2),
            SL(2, 2),
            SL(4, 10),
            SL(5, 2),
            SL(-1, 2),
            SL(0, -1),
            SL(int.MinValue, 2),
            SL(int.MaxValue, 2),
            FK("eta", 0, 0),
            FK("eta", 1, 2),
            FK("eta", 3, 5),
            FK("eta", -1, 0),
            FK("eta", int.MinValue, 0),
            FK("eta", 4, 1),
            FK("^a", 0, 0),
            FK("a$", 0, 0),
            CM("eta"),
            CM("^a"),
            CM("a$"),
        ]);

        // Q601: the three early returns. Each of the four pattern-bearing
        // methods answers before it builds its Regex when the store is empty,
        // except FindLinksetDataKeys, which builds the Regex at 208 whatever the
        // key list holds, so a pattern the pin refuses throws from an empty
        // store there and answers 0 or [] from it in the other three.
        yield return ("pattern-on-empty-store",
        [
            CM("(bad"),
            CM("a"),
            SL(-1, 3),
            SL(2, 1),
            FK("a", 0, 0),
            MD("(bad", ""),
            MD("a", ""),
            FK("(bad", 0, 0),
            S("json"),
        ]);

        // Q601: LinksetDataMultiDelete 270–305. A matching key whose stored
        // password does not match the supplied one stays and is counted in
        // not_deleted; a matching key with an empty stored password is deleted by
        // any pass. The account gives each deleted key's cost back.
        yield return ("multi-delete",
        [
            W("key1", "v", ""),
            W("key2", "v", "pw"),
            W("key3", "v", ""),
            W("other", "v", ""),
            MD("(bad", ""),
            MD("^key", ""),
            MD("^other", "wrong"),
            MD("^(key|other)", "pw"),
            W("keep", "v", ""),
            MD("zz", ""),
            S("over-limit"),
            S("json"),
        ]);

        // Q601: Clear 42–50. It assigns the account rather than running
        // LinksetDataAccountingDelta, so a store that ran past LINKSETDATA_MAX
        // comes back to exactly 131072 free and 0 used, and a cleared store
        // serialises to null again.
        yield return ("clear",
        [
            S("over-limit"),
            X(),
            S("over-limit"),
            S("json"),
            W("a", "1", ""),
            W("b", "2", "p"),
            S("over-limit"),
            S("json"),
            X(),
            S("over-limit"),
            S("json"),
            S("json-length"),
            R("a", ""),
            SL(0, 0),
            FK("a", 0, 0),
            CM("a"),
            W("c", "3", ""),
            S("json"),
            S("order"),
        ]);

        // Q601: a clear of a store that passed the maximum, which is the account
        // TB224's write leaves behind.
        yield return ("clear-a-full-store",
        [
            F("k", 140, 1_000, "x", ""),
            S("over-limit"),
            X(),
            S("over-limit"),
            S("json"),
            W("k0", "s", ""),
            S("over-limit"),
        ]);
    }

    static Step W(string key, string value, string pass) => new()
    {
        Op = "write",
        Key = key,
        Value = value,
        Pass = pass,
    };

    static Step R(string key, string pass) => new() { Op = "read", Key = key, Pass = pass };

    static Step S(string op) => new() { Op = op };

    static Step C(string key, string value, string password) => new()
    {
        Op = "cost",
        Key = key,
        Value = value,
        Password = password,
    };

    static Step P(string password, string pass) => new()
    {
        Op = "check-password",
        Password = password,
        Pass = pass,
    };

    static Step E(string text) => new() { Op = "escape", Text = text };

    static Step L(string key, string pass) => new() { Op = "read-length", Key = key, Pass = pass };

    // Q601: the delete, the three pattern calls, the list and the reset.
    static Step X() => new() { Op = "clear" };

    static Step D(string key, string pass) => new() { Op = "delete", Key = key, Pass = pass };

    static Step SL(int start, int count) => new() { Op = "sub-list", Start = start, Count = count };

    static Step FK(string pattern, int start, int count) => new()
    {
        Op = "find",
        Pattern = pattern,
        Start = start,
        Count = count,
    };

    static Step CM(string pattern) => new() { Op = "count-matches", Pattern = pattern };

    static Step MD(string pattern, string pass) => new()
    {
        Op = "multi-delete",
        Pattern = pattern,
        Pass = pass,
    };

    /// <summary>
    /// <c>count</c> writes of keys <paramref name="prefix"/>0 upward, each with
    /// <paramref name="bytes"/> copies of <paramref name="char"/> as the value.
    /// The values are far too large to record, so the step records the return
    /// codes and the account only.
    /// </summary>
    static Step F(string prefix, int count, int bytes, string character, string pass) => new()
    {
        Op = "fill",
        Prefix = prefix,
        Count = count,
        Bytes = bytes,
        Char = character,
        Pass = pass,
    };

    // ---------------------------------------------------------------- the run

    static List<SortedDictionary<string, object>> Run(List<Step> steps)
    {
        var store = new LinksetData();
        var log = new List<SortedDictionary<string, object>>();
        foreach (Step step in steps)
        {
            switch (step.Op)
            {
                case "write":
                    log.Add(Accounted("write", store, store.AddOrUpdateLinksetDataKey(step.Key, step.Value, step.Pass)));
                    break;
                case "read":
                {
                    string value = store.ReadLinksetData(step.Key, step.Pass);
                    log.Add(new SortedDictionary<string, object> { ["op"] = "read", ["value"] = value });
                    break;
                }
                case "read-length":
                {
                    string value = store.ReadLinksetData(step.Key, step.Pass);
                    log.Add(new SortedDictionary<string, object>
                    {
                        ["op"] = "read-length",
                        ["length"] = value?.Length ?? -1,
                    });
                    break;
                }
                case "over-limit":
                    log.Add(new SortedDictionary<string, object>
                    {
                        ["op"] = "over-limit",
                        ["over"] = store.LinksetDataOverLimit(),
                        ["bytes_used"] = store.BytesUsed,
                        ["bytes_free"] = store.BytesFree,
                    });
                    break;
                case "cost":
                    log.Add(new SortedDictionary<string, object>
                    {
                        ["op"] = "cost",
                        ["cost"] = new LinksetDataEntry(step.Value, step.Password).GetCost(step.Key),
                    });
                    break;
                case "check-password":
                    log.Add(new SortedDictionary<string, object>
                    {
                        ["op"] = "check-password",
                        ["ok"] = new LinksetDataEntry("v", step.Password).CheckPassword(step.Pass),
                    });
                    break;
                case "escape":
                    log.Add(new SortedDictionary<string, object>
                    {
                        ["op"] = "escape",
                        ["escaped"] = JsonSerializer.Serialize(step.Text),
                    });
                    break;
                case "json":
                {
                    string text = store.SerializeLinksetData();
                    log.Add(new SortedDictionary<string, object>
                    {
                        ["op"] = "json",
                        ["document"] = text,
                        // The same serialiser over the same store with the key
                        // collection replaced by an ordinal one, so a document
                        // of more than one key can be compared byte for byte
                        // instead of as the parser reads it.
                        ["ordinal"] = Ordinal(store),
                        ["reload"] = Reload(text),
                    });
                    break;
                }
                case "json-length":
                {
                    string text = store.SerializeLinksetData();
                    log.Add(new SortedDictionary<string, object>
                    {
                        ["op"] = "json-length",
                        ["length"] = text?.Length ?? -1,
                    });
                    break;
                }
                case "json-reload":
                {
                    string text = store.SerializeLinksetData();
                    log.Add(new SortedDictionary<string, object>
                    {
                        ["op"] = "json-reload",
                        ["length"] = text?.Length ?? -1,
                        ["reload"] = ReloadAccount(text),
                    });
                    break;
                }
                case "order":
                    log.Add(new SortedDictionary<string, object>
                    {
                        ["op"] = "order",
                        ["keys"] = store.Data.Keys.ToList(),
                    });
                    break;
                case "fill":
                    log.Add(Fill(store, step));
                    break;

                // Q601. Each of these records the pin's own answer, and a step
                // whose call threw records the throw instead of an answer: the
                // type name and the message, because a caller can tell a
                // `RegexParseException` from an `ArgumentOutOfRangeException`
                // and the row's claim about `Skip` is one of the two.
                case "clear":
                    store.Clear();
                    log.Add(Accounted("clear", store));
                    break;
                case "delete":
                    log.Add(
                        Accounted(
                            "delete",
                            store,
                            store.DeleteLinksetDataKey(step.Key, step.Pass)));
                    break;
                case "sub-list":
                    log.Add(Guarded(
                        "sub-list",
                        "keys",
                        () => store
                            .GetLinksetDataSubList(step.Start ?? 0, step.Count ?? 0)
                            .ToList()));
                    break;
                case "find":
                    log.Add(Guarded(
                        "find",
                        "keys",
                        () => store
                            .FindLinksetDataKeys(step.Pattern, step.Start ?? 0, step.Count ?? 0)
                            .ToList()));
                    break;
                case "count-matches":
                    log.Add(Guarded(
                        "count-matches",
                        "count",
                        () => store.LinksetDataCountMatches(step.Pattern)));
                    break;
                case "multi-delete":
                    log.Add(MultiDelete(store, step));
                    break;
                default:
                    throw new InvalidOperationException($"unknown step {step.Op}");
            }
        }
        return log;
    }

    static SortedDictionary<string, object> Fill(LinksetData store, Step step)
    {
        var codes = new List<string>();
        for (var index = 0; index < step.Count; index++)
        {
            string key = step.Prefix + index.ToString(CultureInfo.InvariantCulture);
            string value = new string(step.Char[0], step.Bytes ?? 0);
            codes.Add(store.AddOrUpdateLinksetDataKey(key, value, step.Pass).ToString(CultureInfo.InvariantCulture));
        }
        return new SortedDictionary<string, object>
        {
            ["op"] = "fill",
            ["rets"] = string.Join(",", codes),
            ["bytes_used"] = store.BytesUsed,
            ["bytes_free"] = store.BytesFree,
        };
    }

    /// <summary>
    /// What the pin's own later read sees of a serialized document:
    /// <c>DeserializeLinksetData</c> 69–115. The entries are recorded in
    /// ordinal key order, because the store holds them in the cultural order of
    /// its <c>SortedList</c> and that order is recorded separately by the
    /// <c>order</c> step.
    /// </summary>
    static SortedDictionary<string, object> Reload(string text)
    {
        if (text == null)
        {
            return null;
        }
        LinksetData back = LinksetData.DeserializeLinksetData(text);
        if (back?.Data == null)
        {
            return new SortedDictionary<string, object> { ["failed"] = true };
        }
        var entries = back.Data
            .OrderBy(pair => pair.Key, StringComparer.Ordinal)
            .Select(pair => new SortedDictionary<string, object>
            {
                ["key"] = pair.Key,
                ["value"] = pair.Value.Value,
                ["password"] = pair.Value.Password,
            })
            .ToList<object>();
        return new SortedDictionary<string, object>
        {
            ["bytes_used"] = back.BytesUsed,
            ["bytes_free"] = back.BytesFree,
            ["entries"] = entries,
        };
    }

    /// <summary>
    /// What <c>SerializeLinksetData</c> 60–67 answers for the same store when
    /// its key collection is an ordinal one. The pin's <c>SortedList</c> is
    /// built with no comparer, so it orders with
    /// <c>Comparer&lt;string&gt;.Default</c>, which is culture-sensitive;
    /// replacing the collection leaves the serialiser, the member names, the
    /// property order and the escapes the pin's own, and gives a document of
    /// more than one key a fixed order to be compared byte for byte against.
    /// The store is put back before the step finishes, so no later step sees it.
    /// </summary>
    static string Ordinal(LinksetData store)
    {
        SortedList<string, LinksetDataEntry> cultural = store.Data;
        try
        {
            var ordinal = new SortedList<string, LinksetDataEntry>(StringComparer.Ordinal);
            foreach (KeyValuePair<string, LinksetDataEntry> pair in cultural)
            {
                ordinal.Add(pair.Key, pair.Value);
            }
            store.Data = ordinal;
            return store.SerializeLinksetData();
        }
        finally
        {
            store.Data = cultural;
        }
    }

    /// <summary>
    /// What the pin's own later read sees of a serialized document, without the
    /// document: <c>DeserializeLinksetData</c> 69–115 answers the account and
    /// the entry count. A store that ran past <c>LINKSETDATA_MAX</c> serialises
    /// a blob over 131 KiB, which the <c>json</c> step would record whole.
    /// </summary>
    static SortedDictionary<string, object> ReloadAccount(string text)
    {
        if (text == null)
        {
            return null;
        }
        LinksetData back = LinksetData.DeserializeLinksetData(text);
        if (back?.Data == null)
        {
            return new SortedDictionary<string, object> { ["failed"] = true };
        }
        return new SortedDictionary<string, object>
        {
            ["bytes_used"] = back.BytesUsed,
            ["bytes_free"] = back.BytesFree,
            ["count"] = back.Data.Count,
        };
    }

    /// <summary>
    /// The account and the key list after a step that answers nothing, which is
    /// what <c>Clear</c> 42–50 does.
    /// </summary>
    static SortedDictionary<string, object> Accounted(string op, LinksetData store) =>
        new()
        {
            ["op"] = op,
            ["bytes_used"] = store.BytesUsed,
            ["bytes_free"] = store.BytesFree,
            ["keys"] = store.Data.Keys.ToList(),
        };

    /// <summary>
    /// One step's answer under <paramref name="field"/>, or the throw the pin
    /// raised instead: `error` carries the exception's type name and `message`
    /// its text, and the answer field is left out. A caller can tell a
    /// <c>RegexParseException</c> from an <c>ArgumentOutOfRangeException</c>, and
    /// which of the two a negative <c>start</c> raises is one of this row's
    /// claims, so the recording keeps both rather than collapsing them.
    /// </summary>
    static SortedDictionary<string, object> Guarded(string op, string field, Func<object> call)
    {
        var entry = new SortedDictionary<string, object> { ["op"] = op };
        try
        {
            entry[field] = call();
        }
        catch (Exception error)
        {
            entry["error"] = error.GetType().FullName;
            entry["message"] = error.Message;
        }
        return entry;
    }

    /// <summary>
    /// <c>LinksetDataMultiDelete</c> 270–305. The returned array is the deleted
    /// keys in the order the pin's iteration produced them; the two <c>out</c>
    /// counts are recorded beside the account, because a matching key whose
    /// password does not match stays in the store and is counted, and a key the
    /// pattern never matched is counted by neither. The account and the surviving
    /// keys are recorded even when the call threw, which is how a pattern the
    /// pin refuses is shown to have deleted nothing.
    /// </summary>
    static SortedDictionary<string, object> MultiDelete(LinksetData store, Step step)
    {
        var entry = new SortedDictionary<string, object> { ["op"] = "multi-delete" };
        try
        {
            string[] matches = store.LinksetDataMultiDelete(
                step.Pattern, step.Pass, out int deleted, out int not_deleted);
            entry["deleted_keys"] = matches.ToList();
            entry["deleted"] = deleted;
            entry["not_deleted"] = not_deleted;
        }
        catch (Exception error)
        {
            entry["error"] = error.GetType().FullName;
            entry["message"] = error.Message;
        }
        entry["bytes_used"] = store.BytesUsed;
        entry["bytes_free"] = store.BytesFree;
        entry["keys"] = store.Data.Keys.ToList();
        return entry;
    }

    static SortedDictionary<string, object> Accounted(string op, LinksetData store, int ret) =>
        new()
        {
            ["op"] = op,
            ["ret"] = ret,
            ["bytes_used"] = store.BytesUsed,
            ["bytes_free"] = store.BytesFree,
            ["keys"] = store.Data.Keys.ToList(),
        };

    // ---------------------------------------------------------- the root bind

    /// <summary>
    /// Why the revision the caller named is not the one this observation was
    /// built from, or <see langword="null"/> when it is.
    /// </summary>
    static string ReferenceMismatch(string revision)
    {
        string root = typeof(Program).Assembly
            .GetCustomAttributes<AssemblyMetadataAttribute>()
            .FirstOrDefault(attribute => attribute.Key == "FerroanRef")?.Value;
        if (string.IsNullOrEmpty(root))
        {
            return "the assembly carries no FerroanRef metadata; build it from the project, not a copied output";
        }
        if (!Path.IsPathFullyQualified(root))
        {
            return $"the reference root {root} is not an absolute path";
        }
        string pin;
        try
        {
            pin = ReferencePins.Revision("OpenSim-Tranquillity");
        }
        catch (Exception error)
        {
            return error.Message;
        }
        if (revision != pin)
        {
            return $"--revision {revision} is not the pin docs/REFERENCES.md records for OpenSim-Tranquillity, {pin}";
        }
        string checkout = Path.Combine(root, "OpenSim-Tranquillity");
        if (!Directory.Exists(checkout))
        {
            return $"the reference root names no OpenSim-Tranquillity checkout at {checkout}";
        }
        string head = Git(checkout, "rev-parse", "HEAD");
        if (head == null)
        {
            return $"could not read the revision of {checkout}";
        }
        return head == pin
            ? null
            : $"{checkout} is at {head}, so the sources compiled are not the pin {pin} this fixture would be labelled with";
    }

    /// <summary>
    /// <c>git</c>'s trimmed standard output, or <see langword="null"/> when the
    /// command could not run or failed. The reference checkout is read, never
    /// modified.
    /// </summary>
    static string Git(string directory, params string[] gitArgs)
    {
        var start = new ProcessStartInfo("git")
        {
            WorkingDirectory = directory,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            UseShellExecute = false,
        };
        start.ArgumentList.Add("-C");
        start.ArgumentList.Add(directory);
        foreach (string argument in gitArgs)
        {
            start.ArgumentList.Add(argument);
        }
        try
        {
            using Process process = Process.Start(start);
            string output = process.StandardOutput.ReadToEnd();
            process.WaitForExit();
            return process.ExitCode == 0 ? output.Trim() : null;
        }
        catch (Exception)
        {
            return null;
        }
    }
}