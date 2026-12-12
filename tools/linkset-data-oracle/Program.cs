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
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.Json.Serialization;
using OpenSim.Region.Framework.Scenes;

/// <summary>
/// The pinned <c>LinksetData</c> store: <c>AddOrUpdateLinksetDataKey</c> 127–158,
/// <c>LinksetDataOverLimit</c> 307–313, <c>ReadLinksetData</c> 364–378,
/// <c>LinksetDataAccountingDelta</c> 385–392, <c>CheckPassword</c> 417–422,
/// <c>GetCost</c> 440–461, <c>MergeLinksetData</c> 321–355 and, since Q601,
/// <c>Clear</c> 42–50, <c>DeleteLinksetDataKey</c> 170–195,
/// <c>FindLinksetDataKeys</c> 205–221, <c>GetLinksetDataSubList</c> 229–243,
/// <c>LinksetDataCountMatches</c> 250–268 and <c>LinksetDataMultiDelete</c>
/// 270–305 at Pin10 <c>7dbaf74dd6</c> — the same bytes as Pin9
/// <c>41f18f983b</c>, git blob <c>bedc85c3254ec682bd6e33be4df4ac9dd3a53da3</c>.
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
/// <para>
/// The Q667 cases run a second store beside the first and merge it in, so
/// every <c>merge</c> step records both roots: the surviving keys, the byte
/// account and the entry count of each, the column each would write with its
/// length and its SHA-256, and what <c>DeserializeLinksetData</c> makes of
/// each column — the state of both sides after a restart. The column is
/// recorded in the ordinal key order Ferroan holds, as the <c>json</c> step's
/// <c>ordinal</c> field is, so the comparison is byte for byte; a store too
/// big to record whole is carried by its length and its digest instead, which
/// is what keeps a near-cap case out of the fixture at 131 KiB.
/// </para>
/// </remarks>
static class Program
{
    const string Fixture = "cases.json";

    /// <summary>
    /// The longest column text the fixture carries whole. A store at the cap
    /// serialises to about 131 KiB, and Q600's two full-store cases already
    /// record their document as a length and a reload verdict for the same
    /// reason; a near-cap merge case would add three more of them. Its length
    /// and its SHA-256 are recorded whatever this is.
    /// </summary>
    const int ColumnRecordLimit = 4096;

    /// <summary>
    /// The longest key the fixture carries as text. A key past the subject cap
    /// the script regex calls run under is 70,000 code units, and the recording
    /// would carry it in every key list a step answers — the write, the find,
    /// the multi-delete's report and its survivors — four times over, in a
    /// fixture that is 110 KiB today. Past this limit a key is recorded as its
    /// length in UTF-16 code units and its SHA-256 over its UTF-8 bytes, the
    /// way a column past <see cref="ColumnRecordLimit"/> is. The Rust replay
    /// encodes a key the same way from the same bytes, so the comparison is
    /// between two digests of one key and not between a text and a
    /// placeholder.
    /// </summary>
    const int KeyRecordLimit = 4096;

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
        [JsonPropertyName("units")]
        public int? Units { get; set; }
        [JsonPropertyName("body")]
        public string Body { get; set; }
        [JsonPropertyName("tail")]
        public string Tail { get; set; }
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

        // ------------------------------------------------------- the merge (Q667)
        //
        // Each of these runs a second store beside the first. The first is the
        // destination root, the second the incoming store `LinkPartsToGroup`
        // hands to `MergeLinksetData`, and the steps below build it through
        // `write-child`, `load-child` and `merge`.
        //
        // Every source below is built from keys whose cultural order and
        // ordinal order coincide, because the pin walks a `SortedList` and
        // Ferroan a `BTreeMap`, and where the two orders differ and the cap
        // bites inside the source the two sides copy different keys. The
        // `source_order` field of each `merge` step records the order the pin
        // actually walked, and `the_merge_source_order_is_the_pins_and_not_the_
        // ordinals` in the Rust tests holds the two together rather than
        // letting the comparison's sort hide a case that had drifted.

        // A whole merge: the root's own key wins, the incoming entries arrive
        // with their passwords, and the incoming store is then cleared and its
        // account reset from 60 bytes to a fresh 0.
        yield return ("merge-basic",
        [
            W("alpha", "one", ""),
            W("shared", "root", "pw"),
            X("beta", "two", ""),
            X("shared", "child", ""),
            X("gamma", "three", "secret"),
            M(),
            X("delta", "four", ""),
            R("beta", ""),
            R("gamma", "secret"),
            R("gamma", ""),
            R("shared", "pw"),
            R("shared", ""),
            S("json"),
        ]);

        // The destination one byte from the cap. The root's own key is skipped
        // before the cap is tested, the first incoming key is copied and
        // carries `BytesUsed` past `LINKSETDATA_MAX` with `BytesFree` clamped
        // at 0, and the keys after it are never visited — the clear drops
        // them, which is section 5 item 17's loss. The store is far too big to
        // record whole, so its column is carried by length and digest.
        yield return ("merge-near-cap",
        [
            F("b", 1, 131_069, "x", ""),
            S("over-limit"),
            X("z0", "v", ""),
            X("z1", "w", ""),
            X("z2", "u", ""),
            X("b0", "other", ""),
            M(),
            S("over-limit"),
            W("new", "value", ""),
            W("b0", "s", ""),
            L("b0", ""),
            L("z0", ""),
        ]);

        // The destination already over the cap, so the copy stops at the first
        // candidate and every key of the source is lost to the clear.
        yield return ("merge-over-limit",
        [
            F("b", 1, 131_069, "x", ""),
            W("z", "v", ""),
            S("over-limit"),
            X("c0", "v", ""),
            X("c1", "w", ""),
            M(),
            S("over-limit"),
            R("c0", ""),
            R("z", ""),
        ]);

        // The incoming store is a column document, loaded the way
        // `SQLiteSimulationData.cs` 1958 loads one, and it carries the three
        // shapes the copy distinguishes: a blank key, which 332–333 skips; a
        // key the root already holds, which 336–337 skips; and a new key, which
        // is copied and charged. The document's own account is 23 bytes, which
        // is not the sum of its entries, and the pin reads it verbatim — the
        // fallback at 94–105 recomputes only when `BytesUsed` is at or below 0.
        yield return ("merge-seeded-column",
        [
            W("shared", "root", "pw"),
            LC(
                """
                {"Data":{"":{"Password":"","Value":"blank"},"shared":{"Password":"child-pw","Value":"from-column"},"zeta":{"Password":"","Value":"nine"}},"BytesFree":131049,"BytesUsed":23}
                """
            ),
            M(),
            R("zeta", ""),
            R("zeta", "anything"),
            R("shared", "pw"),
            R("shared", "child-pw"),
            S("json"),
        ]);

        // The destination is a column document whose account does not match the
        // sum of its entries: `a` costs 2 and `b` costs 35, and the document
        // carries 72, which `DeserializeLinksetData` reads verbatim because
        // `BytesUsed` is above 0 and the fallback at 94–105 is not reached. The
        // merge then adds the one copied entry's 4, so the root answers 76 where
        // an implementation that rebuilt its account from the entries it holds
        // would answer 41. This is the only recorded state in which the two
        // differ, and a column is a cell another server wrote.
        yield return ("merge-loaded-root",
        [
            LR(
                """
                {"Data":{"a":{"Password":"","Value":"1"},"b":{"Password":"p","Value":"22"}},"BytesFree":131000,"BytesUsed":72}
                """
            ),
            X("c", "333", ""),
            M(),
            S("over-limit"),
            R("b", "p"),
            R("b", ""),
            S("json"),
        ]);

        // An empty source. `MergeLinksetData` itself has no `Count() > 0`
        // guard — that is the caller's, at `SceneObjectGroup.cs` 4335 — so the
        // loop runs zero times and the clear still resets an account that was
        // already fresh. Running it twice records that the second is a no-op.
        yield return ("merge-empty-child",
        [
            W("alpha", "one", ""),
            S("merge"),
            S("merge"),
            R("alpha", ""),
            S("json"),
        ]);

        // A column document carrying `BytesUsed` but no `BytesFree`, the shape
        // the withdrawn D195 claimed the two sides read apart. They read it
        // alike: the public parameterless constructor 30–35 sets
        // `BytesFree = LINKSETDATA_MAX`, `DeserializeLinksetData` 77
        // deserialises through it, and System.Text.Json leaves a property the
        // document does not carry alone, so the pin answers the whole account
        // free — the figure `payloads.rs`' `linkset_record` 803–806 answers —
        // and `LinksetDataOverLimit` 307–312, `BytesFree <= 0`, is false on
        // both sides. The `json` step records that the reloaded store
        // re-serialises with the constructor's figure written out. A reader
        // answering 0 for the missing property would diverge from this
        // recording, which is why the entry was withdrawn rather than fixed.
        yield return ("load-bytes-used-only",
        [
            LR(
                """
                {"Data":{"k":{"Password":"","Value":"v"}},"BytesUsed":2}
                """
            ),
            S("over-limit"),
            S("json"),
        ]);

        // A cell no writer produces and the pin still reads: an account of
        // i32::MAX used with the whole account free, loaded verbatim because
        // `BytesUsed` is present. The next write passes the over-limit test
        // and charges its 6 bytes onto that figure. Both sides then wrap the
        // way C# unchecked `int` does — the pin's `BytesUsed += delta` and
        // `LINKSETDATA_MAX - BytesUsed` at 385–391, with no
        // `CheckForOverflowUnderflow` anywhere in the pin — and clamp
        // `BytesFree` at 0, so the wrapped figures are recorded rather than
        // argued: a plain `+` in the port would panic in a debug build where
        // the pin silently wraps, and no earlier case reached past
        // `LINKSETDATA_MAX` into the wrap.
        yield return ("write-onto-corrupted-account",
        [
            LR(
                """
                {"Data":{"k":{"Password":"","Value":"v"}},"BytesFree":131072,"BytesUsed":2147483647}
                """
            ),
            S("over-limit"),
            W("z", "value", ""),
            S("over-limit"),
            S("json"),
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
        // Q601: the case mapping the pin's three pattern methods build with.
        // `LinksetData.cs` 208, 257 and 280 pass `RegexOptions.CultureInvariant`,
        // and the invariant mapping and the current culture's answer differently
        // on exactly one pair of characters, so the four keys below — `i`, `I`,
        // U+0130 and U+0131 — and the four patterns are the whole of it. The
        // sweep that bounded the difference to that one pair, over 2,381 casing
        // pairs on this host's .NET 10, is recorded in `docs/found/Q601.md`.
        // A `RegexOptions.CultureInvariant` match does not read the culture, so
        // the recording does not depend on the culture this oracle pins, and the
        // last `MD` leaves U+0131 in the store, which is what the `json` step
        // shows.
        yield return ("case-invariant-i-family",
        [
            W("i", "1", ""),
            W("I", "2", ""),
            W("İ", "3", ""),
            W("ı", "4", ""),
            W("k", "5", ""),
            S("order"),
            FK("(?i)i", 0, 0),
            FK("(?i)I", 0, 0),
            FK("(?i)[a-z]", 0, 0),
            FK("(?i)İ", 0, 0),
            FK("i", 0, 0),
            CM("(?i)i"),
            CM("(?i)I"),
            CM("(?i)[a-z]"),
            CM("(?i)İ"),
            MD("(?i)i", ""),
            S("order"),
            MD("(?i)[a-z]", ""),
            S("order"),
            MD("(?i)İ", ""),
            S("over-limit"),
            S("json"),
        ]);

        // Q601: a key past the subject cap the script regex calls run under,
        // `regex.subject-chars` 65,536 UTF-16 code units. The pin caps no
        // subject, so all three calls answer normally over a 70,000-unit key and
        // `LinksetDataMultiDelete` 270–305 reports it and gives its cost back.
        // The key is written through a step that carries its shape rather than
        // its text, and every key list past `KeyRecordLimit` is carried as a
        // length and a SHA-256, so the fixture stays small and the comparison is
        // still between the pin's key and this store's. The tail unit is what
        // tells a full scan from a bounded one: `Z` is the key's last unit, so a
        // matcher that stopped at the cap would answer no key to `Z` and 0 from
        // `LinksetDataCountMatches`, where the pin answers the key and 1.
        yield return ("key-past-the-subject-cap",
        [
            WL(70_000, "L", "Z", "v", ""),
            W("LL", "v", ""),
            W("zz", "v", ""),
            S("json-length"),
            FK("Z", 0, 0),
            FK("^L", 0, 0),
            CM("Z"),
            CM("^L"),
            MD("Z", ""),
            S("over-limit"),
            S("json"),
        ]);
        // Q601: the same mapping at the backreference, which is a comparison the
        // run makes and not a fold the parse makes. `(?i)(İ)\1` captures U+0130
        // and then compares it with what follows. Under
        // `RegexOptions.CultureInvariant` U+0130 folds to nothing, so U+0130 U+0069
        // and U+0130 U+0049 both answer no match, and `ii` answers none because
        // the invariant atom is U+0130 alone; under the current culture all three
        // match, and the recording holds the invariant answer. A run that folded
        // with the current culture whatever the caller named would answer three
        // keys and a count of 3 here.
        yield return ("case-invariant-backreference",
        [
            W("İi", "1", ""),
            W("İI", "2", ""),
            W("ii", "3", ""),
            W("zz", "4", ""),
            FK("(?i)(İ)\\1", 0, 0),
            CM("(?i)(İ)\\1"),
            MD("(?i)(İ)\\1", ""),
            S("order"),
            S("json"),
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

    /// <summary>
    /// One write of a key too long to record as text: <paramref name="units"/>
    /// UTF-16 code units, the first <c>units - 1</c> of them
    /// <paramref name="body"/> and the last one <paramref name="tail"/>. The
    /// tail is the key's last unit, so a matcher that stopped short of the
    /// end of the subject still sees the body and misses the tail, which is
    /// what tells a full scan from a bounded one.
    /// </summary>
    static Step WL(int units, string body, string tail, string value, string pass) => new()
    {
        Op = "write-long",
        Units = units,
        Body = body,
        Tail = tail,
        Value = value,
        Pass = pass,
    };

    /// <summary>The key a <c>write-long</c> step describes.</summary>
    static string LongKey(Step step)
    {
        int units = step.Units
            ?? throw new InvalidOperationException("a write-long step carries no units");
        if (units < 1)
        {
            throw new InvalidOperationException("a write-long step needs at least one unit");
        }
        return new string(Body(step)[0], units - 1) + Tail(step);
    }

    /// <summary>The unit a <c>write-long</c> step repeats, or its last one.</summary>
    static string Body(Step step) =>
        step.Body is { Length: 1 }
            ? step.Body
            : throw new InvalidOperationException("a write-long step carries no one-unit body");

    /// <summary>The unit a <c>write-long</c> step ends with.</summary>
    static string Tail(Step step) =>
        step.Tail is { Length: 1 }
            ? step.Tail
            : throw new InvalidOperationException("a write-long step carries no one-unit tail");

    /// <summary>One write into the incoming store the merge takes from.</summary>
    static Step X(string key, string value, string pass) => new()
    {
        Op = "write-child",
        Key = key,
        Value = value,
        Pass = pass,
    };

    /// <summary>
    /// Replace the incoming store with what <c>DeserializeLinksetData</c> 69–115
    /// makes of a column text — the path <c>SQLiteSimulationData.cs</c> 1958
    /// takes, and the only one that can put a blank key into a store, because
    /// <c>AddOrUpdateLinksetDataKey</c> refuses one at 134–135. That is why the
    /// comment above the merge's own guard at 331–333 says "Shouldn't happen but
    /// we wont add invalid kvps".
    /// </summary>
    static Step LC(string text) => new() { Op = "load-child", Text = text };

    /// <summary>
    /// <c>m_rootPart.LinksetData.MergeLinksetData(linkPart.LinksetData)</c>,
    /// the call <c>SceneObjectGroup.LinkPartsToGroup</c> 4345 makes.
    /// </summary>
    static Step M() => new() { Op = "merge" };

    /// <summary>
    /// Replace the destination root with what
    /// <c>DeserializeLinksetData</c> 69–115 makes of a column text — the same
    /// path <c>SQLiteSimulationData.cs</c> 1958 takes for the incoming store.
    /// The account a document carries is read verbatim, and the fallback at
    /// 94–105 recomputes it only when <c>BytesUsed</c> is at or below 0, so a
    /// column whose account does not match the sum of its entries loads with
    /// the account it has. That is the only state in which "the merge added the
    /// copied costs to the account" and "the merge rebuilt the account from the
    /// entries it now holds" answer differently, so one case needs it.
    /// </summary>
    static Step LR(string text) => new() { Op = "load", Text = text };

    // ---------------------------------------------------------------- the run

    static List<SortedDictionary<string, object>> Run(List<Step> steps)
    {
        // The destination root, and the incoming store `MergeLinksetData` takes
        // from. A case that never merges leaves the second one empty, so the
        // extra store changes nothing a Q600 case recorded.
        var store = new LinksetData();
        var incoming = new LinksetData();
        var log = new List<SortedDictionary<string, object>>();
        foreach (Step step in steps)
        {
            switch (step.Op)
            {
                case "write":
                    log.Add(Accounted("write", store, store.AddOrUpdateLinksetDataKey(step.Key, step.Value, step.Pass)));
                    break;
                case "write-long":
                    log.Add(
                        Accounted(
                            "write-long",
                            store,
                            store.AddOrUpdateLinksetDataKey(LongKey(step), step.Value, step.Pass)));
                    break;
                case "write-child":
                    log.Add(Accounted("write-child", incoming, incoming.AddOrUpdateLinksetDataKey(step.Key, step.Value, step.Pass)));
                    break;
                case "load-child":
                    log.Add(Load("load-child", ref incoming, step));
                    break;
                case "load":
                    log.Add(Load("load", ref store, step));
                    break;
                case "merge":
                    log.Add(Merge(store, incoming));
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
                        ["keys"] = Keys(store.Data.Keys),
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
                        () => Keys(store.GetLinksetDataSubList(step.Start ?? 0, step.Count ?? 0))));
                    break;
                case "find":
                    log.Add(Guarded(
                        "find",
                        "keys",
                        () => Keys(store.FindLinksetDataKeys(step.Pattern, step.Start ?? 0, step.Count ?? 0))));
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

    // ------------------------------------------------------- the merge (Q667)

    /// <summary>
    /// Replace the incoming store with what <c>DeserializeLinksetData</c>
    /// 69–115 makes of a column text, and record what it made: the account the
    /// document carried, read verbatim and not recomputed, and its keys.
    /// </summary>
    static SortedDictionary<string, object> Load(string op, ref LinksetData store, Step step)
    {
        LinksetData loaded = LinksetData.DeserializeLinksetData(step.Text);
        if (loaded?.Data == null)
        {
            // The pin answers null here, and a null store throws on its first
            // read. No recorded case reaches this branch and the Rust replay
            // panics on one, so the store is reset only to keep the run going.
            store = new LinksetData();
            return new SortedDictionary<string, object>
            {
                ["op"] = op,
                ["failed"] = true,
            };
        }
        store = loaded;
        return new SortedDictionary<string, object>
        {
            ["op"] = op,
            ["bytes_used"] = store.BytesUsed,
            ["bytes_free"] = store.BytesFree,
            ["count"] = store.Data.Count,
            ["keys"] = Keys(store.Data.Keys),
        };
    }

    /// <summary>
    /// <c>store.MergeLinksetData(incoming)</c>, the call
    /// <c>SceneObjectGroup.LinkPartsToGroup</c> 4345 makes, and both roots
    /// afterwards.
    ///
    /// Every figure the row names is kept on its own side rather than summed:
    /// the surviving keys, the byte account and the entry count of the root and
    /// of the incoming store; the column each would write, with its length and
    /// its SHA-256 over the UTF-8 bytes; and what the pin's own
    /// <c>DeserializeLinksetData</c> makes of each column, which is the state of
    /// both sides after a restart. The columns are recorded in the ordinal key
    /// order Ferroan holds, so the comparison is byte for byte.
    ///
    /// <c>root_before</c> and <c>child_before</c> repeat what the steps above
    /// already logged, and are here so this one step carries the figures the
    /// merge started from. <c>source_order</c> is the one key list
    /// <c>normalise</c> in the Rust tests does not sort: it is the order the
    /// pin's <c>SortedList</c> actually walked, and a case whose cultural and
    /// ordinal orders differ would copy different keys at a cap.
    /// </summary>
    static SortedDictionary<string, object> Merge(LinksetData store, LinksetData incoming)
    {
        var sourceOrder = Keys(incoming.Data.Keys);
        var rootBefore = Roots(store);
        var childBefore = Roots(incoming);
        store.MergeLinksetData(incoming);
        string rootColumn = Ordinal(store);
        string childColumn = Ordinal(incoming);
        return new SortedDictionary<string, object>
        {
            ["op"] = "merge",
            ["source_order"] = sourceOrder,
            ["root_before"] = rootBefore,
            ["child_before"] = childBefore,
            ["root"] = Roots(store),
            ["child"] = Roots(incoming),
            ["root_column"] = Record(rootColumn),
            ["root_column_length"] = rootColumn?.Length ?? -1,
            ["root_column_sha256"] = Digest(rootColumn),
            ["child_column"] = Record(childColumn),
            ["child_column_length"] = childColumn?.Length ?? -1,
            ["child_column_sha256"] = Digest(childColumn),
            ["root_reload"] = Restored(rootColumn),
            ["child_reload"] = Restored(childColumn),
        };
    }

    /// <summary>One root's surviving keys, byte account and entry count.</summary>
    static SortedDictionary<string, object> Roots(LinksetData store) => new()
    {
        ["keys"] = Keys(store.Data.Keys),
        ["bytes_used"] = store.BytesUsed,
        ["bytes_free"] = store.BytesFree,
        ["count"] = store.Data.Count,
    };

    /// <summary>
    /// A column text, or null when it is too long to put in the fixture. Its
    /// length and its digest are recorded beside it either way, so a 131 KiB
    /// near-cap column is still compared byte for byte — through the digest —
    /// without the fixture carrying 131 KiB.
    /// </summary>
    static string Record(string text) =>
        text != null && text.Length <= ColumnRecordLimit ? text : null;

    /// <summary>
    /// What the pin's own later read makes of a column text: the store after a
    /// restart, with its keys in ordinal order, its account and its entry
    /// count. Null for a null column, and <c>failed</c> for a document the
    /// deserialiser could not build a store from.
    /// </summary>
    static SortedDictionary<string, object> Restored(string text)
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
            ["keys"] = Keys(back.Data.Keys.OrderBy(key => key, StringComparer.Ordinal)),
        };
    }

    /// <summary>
    /// The SHA-256 of a column text over its UTF-8 bytes, lowercase hex, or
    /// null for a null column. Both sides hash the same bytes: .NET's string is
    /// UTF-16 and Rust's is UTF-8, and encoding either gives one byte sequence.
    /// </summary>
    static string Digest(string text) =>
        text == null
            ? null
            : Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(text))).ToLowerInvariant();

    /// <summary>
    /// A key list as the fixture carries it: every key as text, or as its
    /// length and its SHA-256 when it is longer than
    /// <see cref="KeyRecordLimit"/>. Every list a step answers goes through
    /// here, so a case that grows a long key later cannot dump it whole.
    /// </summary>
    static List<object> Keys(IEnumerable<string> keys) => keys.Select(KeyRecord).ToList();

    /// <summary>One key of a <see cref="Keys"/> list.</summary>
    static object KeyRecord(string key) =>
        key.Length <= KeyRecordLimit
            ? key
            : (object)new SortedDictionary<string, object>
            {
                ["units"] = key.Length,
                ["sha256"] = Digest(key),
            };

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
            ["keys"] = Keys(store.Data.Keys),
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
            entry["deleted_keys"] = Keys(matches);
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
        entry["keys"] = Keys(store.Data.Keys);
        return entry;
    }

    static SortedDictionary<string, object> Accounted(string op, LinksetData store, int ret) =>
        new()
        {
            ["op"] = op,
            ["ret"] = ret,
            ["bytes_used"] = store.BytesUsed,
            ["bytes_free"] = store.BytesFree,
            ["keys"] = Keys(store.Data.Keys),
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