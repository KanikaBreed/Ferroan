// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// json.txt: P4.F2.6's JSON getter cases (Q360): one llSay line per case on
// channel 0, in the order the script says them, each line a tag (g a get, t a
// type, d a depth case, j an llJson2List answer) and the answer. json.lsl is the
// script. The Rust compare in crates/ferroan-scripting/src/json.rs mirrors the
// same table and rebuilds every answer.

namespace Ferroan.ScriptOracle;

internal static partial class Program
{
    private sealed class JsonSet : RecordingSet
    {
        public override string Name => "json";

        public override string Record(string revision, bool yengine) => RunJson(revision, yengine);

        public override IEnumerable<(string Name, string Text)> Inputs => new[] { ("json.lsl", JsonScript) };
    }

    // P4.F2.6 (Q360). Each case says one line on channel 0, in this order; the
    // Rust compare in crates/ferroan-scripting/src/json.rs mirrors the table.
    // Tags: g llJsonGetValue, t llJsonValueType, d the depth cases, j
    // llJson2List. The constants are the pin's: U+FDD0 invalid, U+FDD1 object,
    // U+FDD2 array, U+FDD3 number, U+FDD4 string, U+FDD5 null, U+FDD6 true,
    // U+FDD7 false (LSLSystemAPI.cs 17875-17882).
    private static readonly string JsonScript = """
        // JSON getters (P4.F2.6, Q360). One llSay line per case, in order.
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

        // A list as text: n<length>, then " <type>:<value>" per element.
        // The type is llGetListEntryType (1 integer, 2 float, 3 string);
        // the value is llList2String, six digits for a float.
        string show(list v)
        {
            integer n = llGetListLength(v);
            string s = "n" + (string)n;
            integer i;
            for (i = 0; i < n; i++)
            {
                s = s + " " + (string)llGetListEntryType(v, i) + ":" + llList2String(v, i);
            }
            return s;
        }

        default
        {
            state_entry()
            {
                llSay(0, "g01 " + llJsonGetValue("true", []));
                llSay(0, "g02 " + llJsonGetValue("{\"greeting\": \"hello\"}", ["greeting"]));
                llSay(0, "g03 " + llJsonGetValue("[10, 20, 30]", [1]));
                llSay(0, "g04 " + llJsonGetValue("{ \"a\" : {\"b\" : 1} }", ["a"]));
                llSay(0, "g05 " + llJsonGetValue("[10, 20.50, 1e2]", [1]));
                llSay(0, "g06 " + llJsonGetValue("[10]", ["a"]));
                llSay(0, "g07 " + llJsonGetValue("{\"a\": 1}", [0]));
                llSay(0, "g08 " + llJsonGetValue(llChar(65279) + "{\"a\": [1, 2]}", ["a", 1]));
                llSay(0, "g09 " + llJsonGetValue("{\"a\": 1}", ["b"]));
                llSay(0, "g10 " + llJsonGetValue("[10]", [5]));
                llSay(0, "g11 " + llJsonGetValue("[10]", [-1]));
                llSay(0, "g12 " + llJsonGetValue("{\"a\": 1, \"a\": 2}", ["a"]));
                llSay(0, "g13 " + llJsonGetValue("True", []));
                llSay(0, "t01 " + llJsonValueType("{\"a\": 1}", []));
                llSay(0, "t02 " + llJsonValueType("[1]", []));
                llSay(0, "t03 " + llJsonValueType("5", []));
                llSay(0, "t04 " + llJsonValueType("\"abc\"", []));
                llSay(0, "t05 " + llJsonValueType("true", []));
                llSay(0, "t06 " + llJsonValueType("false", []));
                llSay(0, "t07 " + llJsonValueType("null", []));
                llSay(0, "t08 " + llJsonValueType("{\"a\": 1}", ["b"]));
                llSay(0, "t09 " + llJsonValueType("\"\\ud800\"", []));
                llSay(0, "d01 " + llJsonGetValue(deep(64), zeros(64)));
                llSay(0, "d02 " + llJsonGetValue(deep(65), zeros(65)));
                llSay(0, "d03 " + llJsonValueType(deep(65), zeros(65)));
                llSay(0, "d04 " + show(llJson2List(deep(65))));
                llSay(0, "j01 " + show(llJson2List("")));
                llSay(0, "j02 " + show(llJson2List("not json")));
                llSay(0, "j03 " + show(llJson2List("[1, 1.0]")));
                llSay(0, "j04 " + show(llJson2List("[3000000000]")));
                llSay(0, "j05 " + show(llJson2List("[1e2]")));
                llSay(0, "j06 " + show(llJson2List("[12345678901234567890]")));
                llSay(0, "j07 " + show(llJson2List("{\"a\": 1, \"b\": \"two\"}")));
                llSay(0, "j08 " + show(llJson2List("[1, [2, 3], {\"b\": 4}]")));
                llSay(0, "j09 " + show(llJson2List("true")));
            }
        }
        """;

    // ── The JSON getters (P4.F2.6, Q360) ─────────────────────────────────────

    /// <summary>
    /// P4.F2.6's cases on one script. Each case says its line on channel 0; the
    /// run ends when state_entry is done and the script waits. An error shout on
    /// the debug channel stops the run, so a case that dies hides nothing.
    /// </summary>
    private static string RunJson(string revision, bool yengine)
    {
        using var h = new SchedulerHarness(withYEngine: yengine);
        RequireEngines(h, yengine);
        UUID item = h.RezScript(JsonScript);
        if (!h.PumpUntil(() => Settled(h, item), Cap))
            throw new InvalidOperationException(
                "the JSON script did not settle: " + h.Diagnose(item) + DiagnoseLoader(h.Loader, item));
        h.PumpFor(TimeSpan.FromMilliseconds(200));
        string state = h.RunStateOf(item);
        if (state != "Waiting")
            throw new InvalidOperationException("the JSON script is " + state + ": " + h.Diagnose(item));
        var sb = new StringBuilder();
        Line(sb, "pin " + revision);
        Line(sb, "engine " + h.Engine.Name);
        Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(JsonScript))));
        Line(sb, "state " + state);
        foreach (var (channel, message) in h.SaidOn)
        {
            if (channel == DebugChannel)
                throw new InvalidOperationException("a JSON case raised an error: " + message);
            Line(sb, "say " + Hex(Encoding.UTF8.GetBytes(message)));
        }
        return sb.ToString();
    }
}
