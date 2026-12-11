// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// parsestring2list.txt: the P4.F2.8 cases (Q362): one LSL script calling
// iwParseString2List once per case in state_entry, saying the entry count, and
// for each element its llGetListEntryType code and llList2String text. The
// `in` lines are the arguments the tool passed to the script; the `out` and
// `elem` lines are what the engine said. The run's culture is en-US, the
// culture the pin region runs these under (Culture.cs 84); the case list
// carries the capitalization and infinity cases that read it.

namespace Ferroan.ScriptOracle;

internal static partial class Program
{
    private sealed class ParseString2ListSet : RecordingSet
    {
        public override string Name => "parsestring2list";

        public override string Record(string revision, bool yengine) => RunParseString2List(revision, yengine);
    }

    // ── The iwParseString2List cases (P4.F2.8, Q362) ─────────────────────────

    /// One element of a list the case passes to the engine: an LSL string,
    /// an LSL integer, an LSL float, a float an LSL expression makes at run
    /// time, or an LSL vector. The float, expression and vector items are the
    /// typed delimiters the Q362 review's cases carry.
    private readonly record struct IwItem(string Kind, string Text, int Number, float[] Components)
    {
        public static IwItem Str(string text) => new("str", text, 0, Array.Empty<float>());

        public static IwItem Int(int number) => new("int", "", number, Array.Empty<float>());

        public static IwItem Float(float value) => new("float", "", 0, new[] { value });

        /// A float the LSL expression <paramref name="expr"/> answers at run
        /// time; <paramref name="value"/> is the f32 it answers, the number
        /// the recorded token carries.
        public static IwItem FloatExpr(string expr, float value) => new("float-expr", expr, 0, new[] { value });

        public static IwItem Vector(float x, float y, float z) =>
            new("vector", "", 0, new[] { x, y, z });
    }

    private sealed record IwCase(int N, string Name, string Src, IwItem[] Seps, IwItem[] Spacers, IwItem[] Args);

    private const string AutocastSrc = "5|1.5|<1, 2, 3>|<1, 0, 0, 0>|11f8aa9c-b071-4242-836b-13b7abe0d489|7";

    // The plan's oracle list for P4.F2.8, one case each. Case 7 carries a real
    // U+200B: the pin's ICU search finds "ab" at index 0 where the ordinal
    // search finds nothing, and the raw length arithmetic then leaves "b".
    private static readonly IwCase[] ParseString2ListCases =
    {
        new(1, "empty-source", "", new[] { IwItem.Str("a") }, new[] { IwItem.Str("b") }, Array.Empty<IwItem>()),
        new(2, "both-delimiter-lists-empty", "hello,world", Array.Empty<IwItem>(), Array.Empty<IwItem>(), Array.Empty<IwItem>()),
        new(3, "leading-separator-keepnulls-0", ",,a,b", new[] { IwItem.Str(",") }, Array.Empty<IwItem>(),
            new[] { IwItem.Str("keepnulls"), IwItem.Int(0) }),
        new(4, "spacer-equals-separator", "a,b|c", new[] { IwItem.Str(",") },
            new[] { IwItem.Str(","), IwItem.Str("|") }, Array.Empty<IwItem>()),
        new(5, "maxsplits-1", "a,b,c", new[] { IwItem.Str(",") }, Array.Empty<IwItem>(),
            new[] { IwItem.Str("maxsplits"), IwItem.Int(1) }),
        new(6, "trim-capitalize", " a , b ", new[] { IwItem.Str(",") }, new[] { IwItem.Str(" ") },
            new[] { IwItem.Str("trimstrings"), IwItem.Int(3), IwItem.Str("capitalize"), IwItem.Int(1) }),
        new(7, "zwsp-separator", "a\u200bb", new[] { IwItem.Str("ab") }, Array.Empty<IwItem>(), Array.Empty<IwItem>()),
        new(8, "autocast-1", AutocastSrc, new[] { IwItem.Str("|") }, Array.Empty<IwItem>(),
            new[] { IwItem.Str("autocast"), IwItem.Int(1) }),
        new(9, "autocast-2-tail", AutocastSrc, new[] { IwItem.Str("|") }, Array.Empty<IwItem>(),
            new[] { IwItem.Str("autocast"), IwItem.Int(2) }),
        new(10, "autocast-2-spacer", "x2.5y|7", new[] { IwItem.Str("|") }, new[] { IwItem.Str("2.5") },
            new[] { IwItem.Str("autocast"), IwItem.Int(2) }),
        new(11, "autocast-unparseable",
            "abc|1.2.3|<1, 2|zzzzzzzz-zzzz-zzzz-zzzz-zzzzzzzzzzzz|99999999999999999999",
            new[] { IwItem.Str("|") }, Array.Empty<IwItem>(),
            new[] { IwItem.Str("autocast"), IwItem.Int(2) }),
        // The Q362 review cases (the fix round): the decomposed match of the
        // review's case A and its reverse A2, the ignorable tag letter of
        // case B, the astral delimiter of case C, the typed delimiters D and
        // E, the typed spacer dedup F, and the capitalization G and H under
        // the run's en-US culture. The engine's answers are the fixtures; the
        // probes recorded the same shapes (docs/found/Q362.md).
        new(12, "decomposed-separator", "a\u00E9z", new[] { IwItem.Str("e\u0301") }, Array.Empty<IwItem>(), Array.Empty<IwItem>()),
        new(13, "decomposed-source", "ae\u0301z", new[] { IwItem.Str("\u00E9") }, Array.Empty<IwItem>(), Array.Empty<IwItem>()),
        new(14, "tag-separator", "abZY", new[] { IwItem.Str("a\U000E0001b") }, Array.Empty<IwItem>(), Array.Empty<IwItem>()),
        new(15, "astral-separator", "a\U0001F600b", new[] { IwItem.Str("\U0001F600") }, Array.Empty<IwItem>(), Array.Empty<IwItem>()),
        new(16, "vector-separator", "A<1, 2, 3>B", new[] { IwItem.Vector(1f, 2f, 3f) }, Array.Empty<IwItem>(), Array.Empty<IwItem>()),
        new(17, "float-separator", "A1E+10B", new[] { IwItem.Float(1e10f) }, Array.Empty<IwItem>(), Array.Empty<IwItem>()),
        new(18, "typed-spacer-dedup", "a<1, 2, 3>b", new[] { IwItem.Vector(1f, 2f, 3f) },
            new[] { IwItem.Vector(1f, 2f, 3f) }, Array.Empty<IwItem>()),
        new(19, "capitalize-sharp-s", "stra\u00DFe", new[] { IwItem.Str(",") }, Array.Empty<IwItem>(),
            new[] { IwItem.Str("capitalize"), IwItem.Int(1) }),
        new(20, "capitalize-dotted-I", "\u0130stanbul", new[] { IwItem.Str(",") }, Array.Empty<IwItem>(),
            new[] { IwItem.Str("capitalize"), IwItem.Int(2) }),
        // The FIX 3 case: under the run's en-US culture an infinite float
        // delimiter reads "\u221e" and matches inside the source, so the case
        // splits into two. The LSL grammar has no float literal that saturates
        // to an infinity \u2014 the compiler writes the word "Infinity", which the
        // assembler reads as text \u2014 so the delimiter is the runtime cast
        // (float)"1e999": the pin's ConvToFloat parses with invariant
        // NumberStyles.Float and answers +inf without throwing (probed at
        // Q362, docs/found/Q362.md).
        new(21, "infinity-float-separator", "A\u221eB",
            new[] { IwItem.FloatExpr("(float)\"1e999\"", float.PositiveInfinity) },
            Array.Empty<IwItem>(), Array.Empty<IwItem>()),
    };

    private static string RunParseString2List(string revision, bool yengine)
    {
        string script = BuildParseString2ListScript();
        // The pin region runs these cases under en-US — the culture its
        // process sets (Culture.cs 84; ProcessSetupService.ApplyDefaults puts
        // it on the current thread and on the default for new threads) — and
        // so does this run: Main sets that culture before every run, so the
        // harness and the script threads it starts see en-US, and the case
        // mapping and the float text read it.
        return RecordParseString2List(script, revision, yengine);
    }

    private static string RecordParseString2List(string script, string revision, bool yengine)
    {
        using var h = new SchedulerHarness(withYEngine: yengine);
        RequireEngines(h, yengine);
        UUID item = h.RezScript(script);
        var tap = new EventTap(h, item);
        if (!tap.PumpUntil(
                () => tap.Finished(SupportedEventList.Events.STATE_ENTRY) && h.Said.Contains("ps2l done"), Cap))
            throw new InvalidOperationException("the parse cases did not finish state_entry: " + h.Diagnose(item));
        if (h.RunStateOf(item) != "Waiting")
            throw new InvalidOperationException("the parse script is " + h.RunStateOf(item));

        // The engine said one count line per case, its elem lines between, and
        // the sentinel last. Anything else stops the run.
        (int Channel, string Message)[] said = h.SaidOn.ToArray();
        var sb = new StringBuilder();
        Line(sb, "pin " + revision);
        Line(sb, "engine " + h.Engine.Name);
        Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(script))));
        int cursor = 0;
        foreach (IwCase c in ParseString2ListCases)
        {
            int index = Next(said, ref cursor);
            string[] head = Part(said[index].Message, 4);
            if (said[index].Channel != 0 || head[0] != "case" || head[1] != c.N.ToString(CultureInfo.InvariantCulture)
                || head[2] != "count" || !int.TryParse(head[3], out int count) || count < 0)
                throw new InvalidOperationException($"case {c.N} has no count line: '{said[index].Message}'");
            Line(sb, $"case {c.N} {c.Name}");
            Line(sb, $"case {c.N} in src {HexOrDash(c.Src)} seps {Items(c.Seps)} spacers {Items(c.Spacers)} args {Items(c.Args)}");
            Line(sb, $"case {c.N} out {count}");
            for (int e = 0; e < count; e++)
            {
                int at = Next(said, ref cursor);
                string[] fields = Part(said[at].Message, 5);
                if (said[at].Channel != 0 || fields[0] != "elem" || fields[1] != c.N.ToString(CultureInfo.InvariantCulture)
                    || fields[2] != e.ToString(CultureInfo.InvariantCulture)
                    || fields[3].Length != 1 || fields[3][0] < '0' || fields[3][0] > '6')
                    throw new InvalidOperationException(
                        $"case {c.N} elem {e} is not an elem line: '{said[at].Message}'");
                Line(sb, $"case {c.N} elem {e} {fields[3]} {HexOrDash(fields[4])}");
            }
        }
        int last = Next(said, ref cursor);
        if (said[last].Channel != 0 || said[last].Message != "ps2l done" || cursor != said.Length)
            throw new InvalidOperationException(
                $"the run ends with '{said[last].Message}' and {said.Length - cursor} lines left, not the sentinel");
        return sb.ToString();
    }

    /// <summary>The index of the next said line, and the cursor past it.</summary>
    private static int Next((int Channel, string Message)[] said, ref int cursor)
    {
        if (cursor >= said.Length)
            throw new InvalidOperationException("the script stopped saying lines early");
        return cursor++;
    }

    /// <summary>Split into at most <paramref name="parts"/> pieces; the last keeps the rest.</summary>
    private static string[] Part(string message, int parts)
    {
        var outp = new string[parts];
        int index = 0;
        int start = 0;
        while (index < parts - 1)
        {
            int at = message.IndexOf(' ', start);
            if (at < 0)
                break;
            outp[index++] = message.Substring(start, at - start);
            start = at + 1;
        }
        outp[parts - 1] = message.Substring(start);
        return outp;
    }

    private static string HexOrDash(string text) => text.Length == 0 ? "-" : Hex(Encoding.UTF8.GetBytes(text));

    /// <summary>
    /// The fixture tokens: <c>i&lt;decimal&gt;</c>, <c>s&lt;hex UTF-8&gt;</c>,
    /// <c>f&lt;8 hex digits of the f32 bits&gt;</c> and
    /// <c>v&lt;three 8-digit bit groups&gt;</c>.
    /// </summary>
    private static string Items(IwItem[] items)
        => items.Length == 0
            ? "-"
            : string.Join(",", items.Select(i => i.Kind switch
            {
                "int" => "i" + i.Number.ToString(CultureInfo.InvariantCulture),
                "float" or "float-expr" => "f" + Bits(i.Components[0]),
                "vector" => "v" + string.Concat(i.Components.Select(Bits)),
                _ => "s" + (i.Text.Length == 0 ? "-" : Hex(Encoding.UTF8.GetBytes(i.Text))),
            }));

    private static string Bits(float value)
        => BitConverter.SingleToUInt32Bits(value).ToString("x8", CultureInfo.InvariantCulture);

    /// <summary>
    /// One LSL script that calls <c>iwParseString2List</c> once per case and
    /// says the result: the count, then every element's entry type and its
    /// <c>llList2String</c> text. The script is generated from the case data,
    /// so the recorded <c>in</c> lines are exactly what the engine was passed.
    /// </summary>
    private static string BuildParseString2ListScript()
    {
        var sb = new StringBuilder();
        sb.Append("default\n{\n    state_entry()\n    {\n");
        sb.Append("        list r;\n        integer i;\n");
        foreach (IwCase c in ParseString2ListCases)
        {
            sb.Append("        r = iwParseString2List(")
              .Append(LslString(c.Src)).Append(", ")
              .Append(LslList(c.Seps)).Append(", ")
              .Append(LslList(c.Spacers)).Append(", ")
              .Append(LslList(c.Args)).Append(");\n");
            sb.Append("        llSay(0, \"case ").Append(c.N.ToString(CultureInfo.InvariantCulture))
              .Append(" count \" + (string)llGetListLength(r));\n");
            sb.Append("        for (i = 0; i < llGetListLength(r); i++)\n        {\n");
            sb.Append("            llSay(0, \"elem ").Append(c.N.ToString(CultureInfo.InvariantCulture))
              .Append(" \" + (string)i + \" \" + (string)llGetListEntryType(r, i) + \" \" + llList2String(r, i));\n");
            sb.Append("        }\n");
        }
        sb.Append("        llSay(0, \"ps2l done\");\n");
        sb.Append("    }\n}\n");
        return sb.ToString();
    }

    /// <summary>An LSL string literal. Only the quote and the backslash are escaped; every other character, U+200B included, is written as it is.</summary>
    private static string LslString(string s)
    {
        var sb = new StringBuilder("\"");
        foreach (char c in s)
        {
            if (c == '"' || c == '\\')
                sb.Append('\\');
            sb.Append(c);
        }
        return sb.Append('"').ToString();
    }

    private static string LslList(IwItem[] items)
        => items.Length == 0
            ? "[]"
            : "[" + string.Join(", ", items.Select(LslItem)) + "]";

    /// <summary>
    /// One item as an LSL literal: a string, an integer, a float in the
    /// round-trip form the grammar's FLOAT_LITERAL takes, a vector in the
    /// grammar's vecLiteral form, or the expression that makes a float at run
    /// time (the grammar's cast).
    /// </summary>
    private static string LslItem(IwItem i) => i.Kind switch
    {
        "int" => i.Number.ToString(CultureInfo.InvariantCulture),
        "float" => LslFloat(i.Components[0]),
        "float-expr" => i.Text,
        "vector" => "<" + string.Join(", ", i.Components.Select(LslFloat)) + ">",
        _ => LslString(i.Text),
    };

    /// <summary>
    /// A float literal that parses back to the same f32. The round-trip form
    /// of 1e10 is "1E+10", which the grammar's EXPONENT rule takes.
    /// </summary>
    private static string LslFloat(float value)
        => value.ToString("R", CultureInfo.InvariantCulture);
}
