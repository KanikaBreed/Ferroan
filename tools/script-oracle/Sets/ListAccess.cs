// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// list-access.txt: the P4.F2.1 cases (Q354), the ll* half of the row: one
// llSay line per case, the case name and the (string) text of the answer, over
// the master list the row names and over the empty list — every getter at every
// index, at the wrapping negative indices and past the end, llGetListEntryType
// of every element, the six-digit list forms, the CastToInt and CastToFloat
// grammar strings and the two tuple parses. list-access.lsl is the script and
// list-access-cases.txt the name and expression of every line, from the same
// case list. The run is the bare-harness run P4.F2.8's is (RunListAccess
// below): the harness carries no scene modules, so the case count is all the
// scene shapes. The Rust compare in
// crates/ferroan-scripting/tests/list_access.rs replays every installed case on
// the Ferroan engine and reads the same text back; the osListAs* half of the
// row waits on the Q418 OSSL routing and that row's compare replays it.

namespace Ferroan.ScriptOracle;

internal static partial class Program
{
    private sealed class ListAccessSet : RecordingSet
    {
        public override string Name => "list-access";

        public override string Record(string revision, bool yengine) =>
            RunListAccess(revision, yengine);

        public override IEnumerable<(string Name, string Text)> Inputs =>
            new[]
            {
                ("list-access.lsl", ListAccessScript()),
                ("list-access-cases.txt", ListAccessCasesText()),
            };
    }

    // ── The list accessors (P4.F2.1) ─────────────────────────────────────────

    // The P4.F2.1 cases (Q354), the ll* half, from the pure-function plan's
    // row: the master list the row names — an int, a float, a float string,
    // "0x1F", a key string, a non-key string, a vector and a rotation — with
    // every getter at every index, at the wrapping negative indices and past
    // the end, and over the empty list; llGetListEntryType of every element;
    // the plan's NaN and 1e10 rows for llList2Integer; the six-digit list
    // forms of llList2String; the CastToInt and CastToFloat grammar strings
    // (Encoding.cs 45-118), whose arms a strtoul or atof cast answers
    // differently; the tuple parses of GetVector3Item and GetQuaternionItem
    // (Encoding.cs 172-227), including the three-part rotation whose w the
    // unit rule leaves; and the key-cast list, where the pin holds the key as
    // the string the script wrote (GenVisitor.cs 695-700) and the engine holds
    // its text form. The osListAs* half of the row waits on the Q418 OSSL
    // routing and stays out of this recording.
    //
    // The run-time specials follow the F1.2 note above: the pin's compiler
    // cannot compile a float literal that saturates to an infinity,
    // so llSqrt(-1) is the NaN and llPow(0.0,-1.0) the +infinity. Every
    // vector and rotation component is non-negative, so the plain five-digit
    // cast of a result keeps no negative zero the pin's Fixed strips
    // (Encoding.cs 128-164).
    private const string MasterList =
        "[7, 2.5, \"1e3\", \"0x1F\", \"00000000-0000-0000-0000-000000000001\", \"hello\", "
        + "<1.5, 2, 3>, <0, 0, 0.3826834, 0.9238795>]";

    // The grammar lists, each element with the name its case carries: the
    // two cast grammars of Encoding.cs, the tuple parses of
    // TryParseLslVector and TryParseLslRotation, and the key-cast list.
    private static readonly (string Name, string Lsl)[] FloatStrings =
    {
        ("dot5", "\".5\""),
        ("five_dot", "\"5.\""),
        ("exp5", "\"1e5\""),
        ("exp39", "\"1e39\""),
        ("neg_exp39", "\"-1e39\""),
        ("hex", "\"0x1F\""),
        ("plus42", "\"+42\""),
        ("space42", "\" 42\""),
        ("word", "\"abc\""),
        ("comma_pair", "\"1, 2\""),
        ("empty", "\"\""),
    };

    private static readonly (string Name, string Lsl)[] IntStrings =
    {
        ("hex", "\"0x1F\""),
        ("hex_lower", "\"0X1f\""),
        ("plain", "\"42\""),
        ("neg17", "\"-17\""),
        ("plus_space5", "\"+ 5\""),
        ("overflow", "\"2147483648\""),
        ("space42", "\" 42\""),
        ("exp1e3", "\"1e3\""),
        ("dot5", "\".5\""),
        ("empty", "\"\""),
    };

    private static readonly (string Name, string Lsl)[] VectorStrings =
    {
        ("inf_part", "\"<1e39, 0, 0>\""),
        ("no_brackets", "\"1, 2, 3\""),
        ("brackets", "\"<1, 2, 3>\""),
        ("garbage", "\"garbage\""),
        ("two_parts", "\"1,2\""),
    };

    private static readonly (string Name, string Lsl)[] RotStrings =
    {
        ("three_zero", "\"<0,0,0>\""),
        ("three_unit", "\"<1,0,0>\""),
        ("four_parts", "\"<0,0,0,0.5>\""),
        ("five_parts", "\"<0.5, 0, 0, 0.5, 0.7071068>\""),
        ("junk", "\"junk\""),
    };

    // The key-cast list: a valid UUID in its standard form, which the engine
    // compresses to sixteen bytes and the handlers read back dashed, a
    // non-UUID text the engine stores as it is, and a comma tuple the engine
    // stores as a key and the pin as the string it is.
    private static readonly (string Name, string Lsl)[] KeyCasts =
    {
        ("compressed", "(key)\"00000000-0000-0000-0000-000000000001\""),
        ("text", "(key)\"abc\""),
        ("stored", "(key)\"1,2,3\""),
    };

    private static string ListOf((string Name, string Lsl)[] items)
        => "[" + string.Join(", ", items.Select(i => i.Lsl)) + "]";

    private static readonly (string Name, string Expr)[] ListAccessCases = BuildListAccessCases();

    private static (string Name, string Expr)[] BuildListAccessCases()
    {
        var cases = new List<(string Name, string Expr)>();
        void Add(string name, string expr) => cases.Add((name, expr));

        Add("length_master", $"llGetListLength({MasterList})");
        Add("length_empty", "llGetListLength([])");
        // Every getter over the master list at every index, at the indices
        // that wrap once and at the two that stay outside, and over the empty
        // list: an implementation that did not wrap, clamped instead, or
        // read a wrong element type answers differently here.
        foreach (var (getter, prefix) in new[]
        {
            ("llList2Integer", "int"),
            ("llList2Float", "float"),
            ("llList2String", "str"),
            ("llList2Key", "key"),
            ("llList2Vector", "vec"),
            ("llList2Rot", "rot"),
        })
        {
            for (int i = 0; i < 8; i++)
            {
                Add($"{prefix}_at_{i}", $"{getter}({MasterList}, {i})");
            }
            Add($"{prefix}_at_neg1", $"{getter}({MasterList}, -1)");
            Add($"{prefix}_at_neg8", $"{getter}({MasterList}, -8)");
            Add($"{prefix}_at_neg9", $"{getter}({MasterList}, -9)");
            Add($"{prefix}_at_past", $"{getter}({MasterList}, 8)");
            Add($"{prefix}_empty", $"{getter}([], 0)");
        }
        // The entry type of every element and of the two positions outside:
        // the stored-code native reads the key string as TYPE_STRING where
        // the pin reads TYPE_KEY, and the empty list answers 0, not 3.
        for (int i = 0; i < 8; i++)
        {
            Add($"type_at_{i}", $"llGetListEntryType({MasterList}, {i})");
        }
        Add("type_past", $"llGetListEntryType({MasterList}, 8)");
        Add("type_empty", "llGetListEntryType([], 0)");
        // The run-time specials: NaN through the float conversion and the six
        // digit form, the +infinity the pin's text spells, and the 1e10 float
        // the integer conversion saturates.
        Add("int_nan", "llList2Integer([llSqrt(-1)], 0)");
        Add("float_nan", "llList2Float([llSqrt(-1)], 0)");
        Add("str_nan", "llList2String([llSqrt(-1)], 0)");
        Add("type_nan", "llGetListEntryType([llSqrt(-1)], 0)");
        Add("int_1e10", "llList2Integer([1e10], 0)");
        Add("float_1e10", "llList2Float([1e10], 0)");
        Add("float_inf", "llList2Float([llPow(0.0,-1.0)], 0)");
        Add("str_inf", "llList2String([llPow(0.0,-1.0)], 0)");
        // The two cast grammars, element by element: the hex arm and the
        // overflow arm of CastToInt, the mantissa arms and the infinity of
        // CastToFloat, where the engine's strtoul and atof answer the hex,
        // the word and the overflow differently.
        for (int i = 0; i < FloatStrings.Length; i++)
        {
            Add($"fstr_{FloatStrings[i].Name}", $"llList2Float({ListOf(FloatStrings)}, {i})");
        }
        for (int i = 0; i < IntStrings.Length; i++)
        {
            Add($"istr_{IntStrings[i].Name}", $"llList2Integer({ListOf(IntStrings)}, {i})");
        }
        // The tuple parses: the part that saturates to an infinity is refused
        // (a bad part fails the parse), the bracket-free tuple parses, the
        // garbage and the short tuple do not, and the rotation's three-part
        // form takes the w the unit rule leaves — 1 for <0,0,0> and 0 for
        // <1,0,0>, where a threshold other than zero answers differently.
        for (int i = 0; i < VectorStrings.Length; i++)
        {
            Add($"vparse_{VectorStrings[i].Name}", $"llList2Vector({ListOf(VectorStrings)}, {i})");
        }
        for (int i = 0; i < RotStrings.Length; i++)
        {
            Add($"rparse_{RotStrings[i].Name}", $"llList2Rot({ListOf(RotStrings)}, {i})");
        }
        // The key-cast list: the key's text through llList2Key, the entry
        // type of each form, the integer cast of the compressed key's text,
        // and the tuple the stored key text parses as.
        for (int i = 0; i < KeyCasts.Length; i++)
        {
            Add($"key_{KeyCasts[i].Name}", $"llList2Key({ListOf(KeyCasts)}, {i})");
            Add($"type_key_{KeyCasts[i].Name}", $"llGetListEntryType({ListOf(KeyCasts)}, {i})");
        }
        Add("int_key_compressed", $"llList2Integer({ListOf(KeyCasts)}, 0)");
        Add("vec_key_stored", $"llList2Vector({ListOf(KeyCasts)}, 2)");
        return cases.ToArray();
    }

    /// <summary>The P4.F2.1 script: one llSay line per case, in list order.</summary>
    private static string ListAccessScript()
    {
        var sb = new StringBuilder();
        sb.Append("default\n{\n    state_entry()\n    {\n");
        foreach (var (name, expr) in ListAccessCases)
        {
            sb.Append("        llSay(0, \"").Append(name).Append(" \" + (string)(").Append(expr).Append("));\n");
        }
        sb.Append("    }\n}\n");
        return sb.ToString();
    }

    /// <summary>list-access-cases.txt: the case name and expression of every said line, tab separated.</summary>
    private static string ListAccessCasesText()
    {
        var sb = new StringBuilder();
        foreach (var (name, expr) in ListAccessCases)
        {
            sb.Append(name).Append('\t').Append(expr).Append('\n');
        }
        return sb.ToString();
    }

    // The P4.F2.1 run (Q354): the list-access cases, one said line each, in
    // the shape the F1.2 run records — the pin, the engine, the script hash,
    // every channel-0 said line as hex, and the queue the script is left with.
    // The harness stays bare, as the P4.F2.8 run's does: the run records what
    // the script says and nothing reads the chat, and the bare scene carries
    // the case count without the modules that shape it.
    private static string RunListAccess(string revision, bool yengine)
    {
        using var h = new SchedulerHarness(withYEngine: yengine);
        RequireEngines(h, yengine);

        string source = ListAccessScript();
        UUID item = h.RezScript(source);
        var tap = new EventTap(h, item);
        if (!tap.PumpUntil(() => h.SaidOn.Count >= ListAccessCases.Length && h.RunStateOf(item) == "Waiting", Cap))
            throw new InvalidOperationException("the list-access script did not say every case: " + h.Diagnose(item));
        // A fixed window after it, so a line that comes later is recorded too.
        tap.PumpFor(TimeSpan.FromMilliseconds(500));
        if (h.RunStateOf(item) != "Waiting")
            throw new InvalidOperationException("the list-access script is " + h.RunStateOf(item));
        if (h.SaidOn.Count != ListAccessCases.Length)
            throw new InvalidOperationException($"the list-access script said {h.SaidOn.Count} lines, not {ListAccessCases.Length}");

        var sb = new StringBuilder();
        Line(sb, "pin " + revision);
        Line(sb, "engine " + h.Engine.Name);
        Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(source))));
        foreach (var (channel, message) in h.SaidOn)
        {
            if (channel != 0)
                throw new InvalidOperationException("the list-access script said on channel " + channel);
            Line(sb, "said " + channel + " " + Hex(Encoding.UTF8.GetBytes(message)));
        }
        Line(sb, "queue " + tap.Queue().Count);
        return sb.ToString();
    }
}
