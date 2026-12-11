// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// json-set.txt: P4.F2.7's JSON setter cases (Q361): one llSay line per case, in
// the order the script says them — llJsonSetValue and llList2Json, plus the two
// getters read through the key specifier the boundary renders. Each decoded line
// is its tag (`s` a set or a getter read, `L` a build) and the document the
// setter answered, hex encoded, after the header lines: the pin, the engine, the
// script's SHA-256 and the state the run ended in. json-set.lsl is the script.
// The Rust compare in crates/ferroan-scripting/src/json.rs mirrors the same
// table, and crates/ferroan-scripting/tests/json_set_host.rs runs the same cases
// through the script host.

namespace Ferroan.ScriptOracle;

internal static partial class Program
{
    private sealed class JsonSetSet : RecordingSet
    {
        public override string Name => "json-set";

        public override string Record(string revision, bool yengine) => RunJsonSet(revision, yengine);

        public override IEnumerable<(string Name, string Text)> Inputs => new[] { ("json-set.lsl", JsonSetScript) };
    }

    // The JSON setters of P4.F2.7 (Q361): llJsonSetValue and llList2Json, one
    // llSay line per case, plus the two getters read through the same
    // specifier boundary. The bodies follow Phlox's LSLSystemAPI.cs at the
    // pin (7dbaf74dd6): llJsonSetValue at 17885-17905 with its node tree,
    // JsonSetAtPath, JsonBuildRest and JsonValueToNode; llList2Json at
    // 18133-18167 with JsonValueFromObject and IsFramedJson. The cases carry
    // the row's named behaviors — the empty specifier list answers
    // JSON_INVALID, object member order is kept — and the arms that differ
    // from the getters: the first-match duplicate key, the float specifier's
    // text, the bare JSON number value, the untrimmed quote, and the key
    // element, which the pin's lists hold as a string (16128-16129). s40 and
    // s41 read a member by that key specifier through llJsonGetValue and
    // llJsonValueType, so the recording pins the shared key-to-text mapping
    // on the getter path too; s42 sets a quoted-string value, which
    // JsonValueToNode (17999-18009) frames only as an object or an array and
    // so quotes — unlike IsFramedJson (18196-18202), which llList2Json's
    // string arm uses and which does accept a parseable quoted string.
    // s43-s46 key a member with a vector and a rotation specifier, on an empty
    // object and on the empty document, which JsonSetAtPath (18066-18069) and
    // JsonBuildRest (18108, 18120) both render with spec.ToString() —
    // OpenMetaverse's <x, y, z> and <x, y, z, w> at libopenmetaverse
    // a3596616c1, the general format and not the six-digit Fixed L18-L20
    // write; s47 and s48 key with an infinite float, whose ToString() under
    // the run's en-US culture (Culture.cs 84, 99-107) reads ∞ and -∞ and not
    // the invariant words, the infinity made by the runtime cast
    // (float)"1e999" because the LSL grammar has no float literal that
    // saturates (docs/found/Q362.md).
    private static readonly string JsonSetScript = """
        // JSON setters (P4.F2.7, Q361). One llSay line per case, in order.
        // The helpers are top-level functions and each loop variable is
        // declared before its for: Phlox's grammar takes event definitions
        // only in a state block, and a for-init is an expression, not a
        // declaration (grammar/LSL.g: stateBlockContent, funcDef, forStmt).

        // A document with d nested arrays around 1.
        string deep(integer d)
        {
            string s = "1";
            integer i;
            for (i = 0; i < d; i++)
            {
                s = "[" + s + "]";
            }
            return s;
        }

        // A specifier list of n integer zeros.
        list zeros(integer n)
        {
            list s = [];
            integer i;
            for (i = 0; i < n; i++)
            {
                s = s + [0];
            }
            return s;
        }

        default
        {
            state_entry()
            {
                key k = "12345678-1234-1234-1234-123456789abc";
                llSay(0, "s01 " + llJsonSetValue("{}", [], "x"));
                llSay(0, "s02 " + llJsonSetValue("", [0], "x"));
                llSay(0, "s03 " + llJsonSetValue("", ["a"], "x"));
                llSay(0, "s04 " + llJsonSetValue("{\"a\": 1}", ["a"], "x"));
                llSay(0, "s05 " + llJsonSetValue("{\"b\": 1, \"a\": 2}", ["c"], "x"));
                llSay(0, "s06 " + llJsonSetValue("{\"b\": 1, \"a\": 2}", ["b"], "x"));
                llSay(0, "s07 " + llJsonSetValue("{\"a\": 1, \"a\": 2}", ["a"], "x"));
                llSay(0, "s08 " + llJsonSetValue("[10, 20, 30]", [1], "x"));
                llSay(0, "s09 " + llJsonSetValue("[10, 20, 30]", [3], "x"));
                llSay(0, "s10 " + llJsonSetValue("[10, 20, 30]", [JSON_APPEND], "x"));
                llSay(0, "s11 " + llJsonSetValue("[10, 20, 30]", [5], "x"));
                llSay(0, "s12 " + llJsonSetValue("[10, 20, 30]", [1], JSON_DELETE));
                llSay(0, "s13 " + llJsonSetValue("{\"a\": 1, \"b\": 2}", ["a"], JSON_DELETE));
                llSay(0, "s14 " + llJsonSetValue("{\"a\": 1}", ["b"], JSON_DELETE));
                llSay(0, "s15 " + llJsonSetValue("{\"a\": {\"b\": 1}}", ["a", "b"], "x"));
                llSay(0, "s16 " + llJsonSetValue("{\"a\": 5}", ["a", 0], "x"));
                llSay(0, "s17 " + llJsonSetValue("[10, 20]", ["0"], "x"));
                llSay(0, "s18 " + llJsonSetValue("[10, 20]", [2.0], "x"));
                llSay(0, "s19 " + llJsonSetValue("[10, 20]", [-1.0], "x"));
                llSay(0, "s20 " + llJsonSetValue("[10, 20]", [2.5], "x"));
                llSay(0, "s21 " + llJsonSetValue("{\"a\": 1}", [2.5], "x"));
                llSay(0, "s22 " + llJsonSetValue("{\"k\": 1.50, \"s\": \" a \"}", ["j"], "x"));
                llSay(0, "s23 " + llJsonSetValue("{\"k\": \"\\u0041\"}", ["j"], "x"));
                llSay(0, "s24 " + llJsonSetValue("{\"\\u0041\": 1}", ["j"], "x"));
                llSay(0, "s25 " + llJsonSetValue(llChar(65279) + "{\"a\": 1}", ["b"], "x"));
                llSay(0, "s26 " + llJsonSetValue("not json", [0], "x"));
                llSay(0, "s27 " + llJsonSetValue(deep(65), zeros(65), "x"));
                llSay(0, "s28 " + llJsonSetValue("[" + llGetSubString(llChar(128512), 0, 0) + "]", [0], "x"));
                llSay(0, "s29 " + llJsonSetValue("", [0], "42"));
                llSay(0, "s30 " + llJsonSetValue("", [0], " x "));
                llSay(0, "s31 " + llJsonSetValue("", [0], " 42 "));
                llSay(0, "s32 " + llJsonSetValue("", [0], JSON_TRUE));
                llSay(0, "s33 " + llJsonSetValue("", [0, 0], "{\"a\": 1}"));
                llSay(0, "s34 " + llJsonSetValue("[10]", [-1], JSON_DELETE));
                llSay(0, "s35 " + llJsonSetValue("", [0], "a\"b\\c\td"));
                llSay(0, "s36 " + llJsonSetValue("{\"a\": 1}", [k], "x"));
                llSay(0, "s37 " + llJsonSetValue("[[1, 2], [3, 4]]", [0, 1], "x"));
                llSay(0, "s38 " + llJsonSetValue("[10, 20]", [" 1 "], "x"));
                llSay(0, "s39 " + llJsonSetValue("{\"a\": 1}", [2], "x"));
                llSay(0, "s40 " + llJsonGetValue("{\"12345678-1234-1234-1234-123456789abc\": 1}", [k]));
                llSay(0, "s41 " + llJsonValueType("{\"12345678-1234-1234-1234-123456789abc\": 1}", [k]));
                llSay(0, "s42 " + llJsonSetValue("{\"a\": 0}", ["a"], "\"q\""));
                llSay(0, "s43 " + llJsonSetValue("{}", [<1, 2.5, -3>], "x"));
                llSay(0, "s44 " + llJsonSetValue("", [<1, 2.5, -3>], "x"));
                llSay(0, "s45 " + llJsonSetValue("{}", [<0, 0, 0, 1>], "x"));
                llSay(0, "s46 " + llJsonSetValue("", [<0, 0, 0, 1>], "x"));
                llSay(0, "s47 " + llJsonSetValue("{}", [(float)"1e999"], "x"));
                llSay(0, "s48 " + llJsonSetValue("{}", [(float)"-1e999"], "x"));
                llSay(0, "L01 " + llList2Json(JSON_ARRAY, [1, 2.5, "hi", JSON_NULL]));
                llSay(0, "L02 " + llList2Json(JSON_ARRAY, []));
                llSay(0, "L03 " + llList2Json(JSON_OBJECT, ["a", 1, "b", "two"]));
                llSay(0, "L04 " + llList2Json(JSON_OBJECT, []));
                llSay(0, "L05 " + llList2Json(JSON_OBJECT, ["a", 1, "b"]));
                llSay(0, "L06 " + llList2Json(JSON_OBJECT, [1, "x"]));
                llSay(0, "L07 " + llList2Json("array", [1]));
                llSay(0, "L08 " + llList2Json(JSON_ARRAY, [1.0 / 3.0]));
                llSay(0, "L09 " + llList2Json(JSON_ARRAY, [1e9]));
                llSay(0, "L10 " + llList2Json(JSON_ARRAY, [-0.0]));
                llSay(0, "L11 " + llList2Json(JSON_ARRAY, [llSqrt(-1.0)]));
                llSay(0, "L12 " + llList2Json(JSON_ARRAY, [llPow(0.0, -1.0)]));
                llSay(0, "L13 " + llList2Json(JSON_ARRAY, [0.0 - llPow(0.0, -1.0)]));
                llSay(0, "L14 " + llList2Json(JSON_ARRAY, ["  hi  "]));
                llSay(0, "L15 " + llList2Json(JSON_ARRAY, [" true ", JSON_FALSE]));
                llSay(0, "L16 " + llList2Json(JSON_ARRAY, ["42"]));
                llSay(0, "L17 " + llList2Json(JSON_ARRAY, ["[1, 2]", "{\"a\": 1}", "\"x\""]));
                llSay(0, "L18 " + llList2Json(JSON_ARRAY, [<1, 2.5, -3>]));
                llSay(0, "L19 " + llList2Json(JSON_ARRAY, [<123456.789, 0.0234375, 0.0078125>]));
                llSay(0, "L20 " + llList2Json(JSON_ARRAY, [<0, 0, 0, 1>]));
                llSay(0, "L21 " + llList2Json(JSON_ARRAY, [k]));
                llSay(0, "L22 " + llList2Json(JSON_OBJECT, [k, "v"]));
                llSay(0, "L23 " + llList2Json(JSON_OBJECT, ["a", "[1]"]));
                llSay(0, "L24 " + llList2Json(JSON_ARRAY, [NULL_KEY]));
            }
        }
        """;

    /// <summary>
    /// The P4.F2.7 run (Q361): llJsonSetValue and llList2Json, one llSay line per case. The setters
    /// never throw — the pin's bare catch (17904, 18166) answers the runtime's exceptions with
    /// JSON_INVALID — so a script that reaches the end says every case, and a shout on the debug
    /// channel means a case faulted somewhere the pin does not catch.
    /// </summary>
    private static string RunJsonSet(string revision, bool yengine)
    {
        using var h = new SchedulerHarness(withYEngine: yengine);
        RequireEngines(h, yengine);
        UUID item = h.RezScript(JsonSetScript);
        if (!h.PumpUntil(() => Settled(h, item), Cap))
            throw new InvalidOperationException(
                "the JSON setter script did not settle: " + h.Diagnose(item) + DiagnoseLoader(h.Loader, item));
        h.PumpFor(TimeSpan.FromMilliseconds(200));
        string state = h.RunStateOf(item);
        if (state != "Waiting")
            throw new InvalidOperationException("the JSON setter script is " + state + ": " + h.Diagnose(item));
        var sb = new StringBuilder();
        Line(sb, "pin " + revision);
        Line(sb, "engine " + h.Engine.Name);
        Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(JsonSetScript))));
        Line(sb, "state " + state);
        foreach (var (channel, message) in h.SaidOn)
        {
            if (channel == DebugChannel)
                throw new InvalidOperationException("a JSON setter case raised an error: " + message);
            Line(sb, "say " + Hex(Encoding.UTF8.GetBytes(message)));
        }
        return sb.ToString();
    }
}
