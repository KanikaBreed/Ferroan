// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// listmatch.txt: the P4.F2.9 cases (Q363), the five list match and edit
// functions of crates/ferroan-scripting (Phlox's LSLSystemAPI.cs 16617-16758
// at the pin), recorded as two runs in one file on a real Phlox engine. The
// header names the revision (`pin`), the engine, and the SHA-256 of each
// generated LSL source: `script` for the value run, `shoutscript` for the
// shout run. `section values` holds the 76 cases — each `case <n> <name>`
// line opens one, its `in` line the call and its arguments (`-` an empty
// list, otherwise comma-separated items: `i` an integer, `s` a string whose
// text is hex, `f` a float whose f32 bits are eight hex digits, `v` a vector
// as three such groups, `q` a rotation as four), its `shout` line the
// debug-channel message the engine made for the case (hex, `-` when none),
// its `out` line the integer the call answered or, for the three list
// functions, the result's length, and its `elem <i> <type> <text>` lines what
// llGetListEntryType and llList2String read for element `i`. `nan-source` and
// `nan-vector` carry the hex of the two LSL expressions the NaN cases are
// built from, because no literal or cast spells a NaN. `section shouts` holds
// the four shouting calls on the frozen clock: each `shout <name>` line with
// its `text` (the debug-channel message in hex), its `wake` in milliseconds
// and its `runstate`, and the last line says whether the script kept running.
// Every case's answer and every shout is checked before it is recorded, and a
// misspelled name or a wrong count stops the run. The run's culture is the
// server's en-US; the fixtures README describes what the Rust ports compare.

namespace Ferroan.ScriptOracle;

internal static partial class Program
{
    private sealed class ListMatchSet : RecordingSet
    {
        public override string Name => "listmatch";

        public override string Record(string revision, bool yengine) => RunListMatchEdit(revision, yengine);
    }

    // ── The list match and edit cases (P4.F2.9, Q363) ────────────────────────

    /// <summary>
    /// One element of a list a case passes to the engine: an LSL string, an LSL
    /// integer, an LSL float, an LSL vector, an LSL rotation, or a piece of LSL
    /// source the case builds itself. The source arm is how a NaN reaches a
    /// list, since no literal and no cast spells one.
    /// </summary>
    private readonly record struct LeItem(
        string Kind, string Text, int Number, float[] Components, string Source)
    {
        public static LeItem Str(string text) => new("str", text, 0, Array.Empty<float>(), "");

        public static LeItem Int(int number) => new("int", "", number, Array.Empty<float>(), "");

        public static LeItem Float(float value) => new("float", "", 0, new[] { value }, "");

        public static LeItem Vector(float x, float y, float z) =>
            new("vector", "", 0, new[] { x, y, z }, "");

        public static LeItem Quat(float x, float y, float z, float w) =>
            new("quat", "", 0, new[] { x, y, z, w }, "");

        /// <summary>
        /// An element whose LSL is a piece of source rather than a literal. The
        /// fixture records the value the element holds and the header records
        /// the source, because a NaN is the one value no LSL literal or cast
        /// spells: <c>Encoding.CastToFloat</c> runs its own regex first, so
        /// "NaN" matches nothing and parses as 0.0.
        /// </summary>
        public LeItem Built(string source) => this with { Source = source };
    }

    /// <summary>
    /// One recorded call. <c>Kind</c> picks the function and which of the five
    /// fields it reads: <c>match</c> takes A, B and P (the match type),
    /// <c>includes</c> takes A, B and P (any), <c>reverse</c> takes A and P (the
    /// stride), <c>remove</c> takes A, B, P (the count) and Q (the mode), and
    /// <c>dupes</c> takes A.
    /// </summary>
    private sealed record LeCase(int N, string Name, string Kind, LeItem[] A, LeItem[] B, int P, int Q);

    /// <summary>The NaN the engine's own division makes, as LSL source.</summary>
    private const string NanSource = "llList2Float([0.0 / 0.0], 0)";

    /// <summary>A vector whose X is that NaN, as LSL source.</summary>
    private const string VectorNanSource = "<" + NanSource + ", 0.0, 0.0>";

    private static LeItem LeNan() => LeItem.Float(float.NaN).Built(NanSource);

    // The P4.F2.9 oracle list, one case each, plus the cases that tell the
    // three equalities apart: a NaN float matches itself under Distinct and
    // under object.Equals but not under listCompare's !=, an int 1 does not
    // match a float 1.0, and any other `any` takes the "every element" arm.
    private static readonly LeCase[] ListMatchEditCases =
    {
        // iwMatchList (LSLSystemAPI.cs 16635-16665).
        new(1, "match-equal-two-empty", "match", Array.Empty<LeItem>(), Array.Empty<LeItem>(), -1, 0),
        new(2, "match-equal-one-empty", "match", new[] { LeItem.Int(1) }, Array.Empty<LeItem>(), -1, 0),
        new(3, "match-regex-one-empty", "match", Array.Empty<LeItem>(), new[] { LeItem.Int(1) }, 2, 0),
        new(4, "match-equal-same", "match",
            new[] { LeItem.Int(1), LeItem.Int(2), LeItem.Int(3) },
            new[] { LeItem.Int(1), LeItem.Int(2), LeItem.Int(3) }, -1, 0),
        new(5, "match-equal-value", "match",
            new[] { LeItem.Int(1), LeItem.Int(2), LeItem.Int(3) },
            new[] { LeItem.Int(1), LeItem.Int(2), LeItem.Int(4) }, -1, 0),
        new(6, "match-equal-length", "match",
            new[] { LeItem.Int(1), LeItem.Int(2) },
            new[] { LeItem.Int(1), LeItem.Int(2), LeItem.Int(3) }, -1, 0),
        new(7, "match-head", "match",
            new[] { LeItem.Int(1), LeItem.Int(2), LeItem.Int(3) },
            new[] { LeItem.Int(1), LeItem.Int(2) }, 0, 0),
        new(8, "match-head-not", "match",
            new[] { LeItem.Int(1), LeItem.Int(2), LeItem.Int(3) },
            new[] { LeItem.Int(3), LeItem.Int(2) }, 0, 0),
        new(9, "match-tail", "match",
            new[] { LeItem.Int(1), LeItem.Int(2), LeItem.Int(3) },
            new[] { LeItem.Int(2), LeItem.Int(3) }, 1, 0),
        new(10, "match-tail-not", "match",
            new[] { LeItem.Int(1), LeItem.Int(2), LeItem.Int(3) },
            new[] { LeItem.Int(1), LeItem.Int(3) }, 1, 0),
        new(11, "match-int-float", "match",
            new[] { LeItem.Int(1) }, new[] { LeItem.Float(1.0f) }, -1, 0),
        new(12, "match-float-text", "match",
            new[] { LeItem.Float(1.5f) }, new[] { LeItem.Float(1.5f) }, -1, 0),
        new(13, "match-nan", "match", new[] { LeNan() }, new[] { LeNan() }, -1, 0),
        new(14, "match-vector", "match",
            new[] { LeItem.Vector(1f, 2f, 3f) }, new[] { LeItem.Vector(1f, 2f, 3f) }, -1, 0),
        new(15, "match-rotation", "match",
            new[] { LeItem.Quat(0f, 0f, 0f, 1f) }, new[] { LeItem.Quat(0f, 0f, 0f, 1f) }, -1, 0),
        new(16, "match-mixed-types", "match",
            new[] { LeItem.Int(1), LeItem.Str("a"), LeItem.Vector(1f, 2f, 3f) },
            new[] { LeItem.Int(1), LeItem.Str("a"), LeItem.Vector(1f, 2f, 3f) }, -1, 0),
        new(17, "match-mixed-wrong-type", "match",
            new[] { LeItem.Int(1), LeItem.Str("a"), LeItem.Vector(1f, 2f, 3f) },
            new[] { LeItem.Int(1), LeItem.Str("a"), LeItem.Vector(1f, 2f, 3.5f) }, -1, 0),
        new(18, "match-key-case", "match",
            new[] { LeItem.Str("11f8aa9c-b071-4242-836b-13b7abe0d489") },
            new[] { LeItem.Str("11F8AA9C-B071-4242-836B-13B7ABE0D489") }, -1, 0),
        new(19, "match-include-type", "match",
            new[] { LeItem.Int(1), LeItem.Int(2) }, new[] { LeItem.Int(1), LeItem.Int(2) }, -2, 0),
        new(20, "match-regex-shout", "match",
            new[] { LeItem.Int(1), LeItem.Int(2) }, new[] { LeItem.Int(1), LeItem.Int(2) }, 2, 0),
        new(21, "match-count-shout", "match",
            new[] { LeItem.Int(1), LeItem.Int(2) }, new[] { LeItem.Int(1), LeItem.Int(2) }, 3, 0),
        new(22, "match-count-regex-shout", "match",
            new[] { LeItem.Int(1), LeItem.Int(2) }, new[] { LeItem.Int(1), LeItem.Int(2) }, 4, 0),
        // iwListIncludesElements (16667-16690).
        new(23, "includes-int-float", "includes",
            new[] { LeItem.Int(1), LeItem.Int(2) }, new[] { LeItem.Float(1.0f) }, 1, 0),
        new(24, "includes-any-hit", "includes",
            new[] { LeItem.Int(1), LeItem.Int(2), LeItem.Int(3) },
            new[] { LeItem.Int(2), LeItem.Int(9) }, 1, 0),
        new(25, "includes-any-miss", "includes",
            new[] { LeItem.Int(1), LeItem.Int(2), LeItem.Int(3) },
            new[] { LeItem.Int(4) }, 1, 0),
        new(26, "includes-all-yes", "includes",
            new[] { LeItem.Int(1), LeItem.Int(2), LeItem.Int(3) },
            new[] { LeItem.Int(3), LeItem.Int(1) }, 0, 0),
        new(27, "includes-all-no", "includes",
            new[] { LeItem.Int(1), LeItem.Int(2), LeItem.Int(3) },
            new[] { LeItem.Int(3), LeItem.Int(4) }, 0, 0),
        new(28, "includes-empty-elements", "includes",
            new[] { LeItem.Int(1) }, Array.Empty<LeItem>(), 1, 0),
        new(29, "includes-empty-src", "includes",
            Array.Empty<LeItem>(), new[] { LeItem.Int(1) }, 0, 0),
        new(30, "includes-any-2", "includes",
            new[] { LeItem.Int(1), LeItem.Int(2) },
            new[] { LeItem.Int(1), LeItem.Int(2) }, 2, 0),
        new(31, "includes-nan", "includes",
            new[] { LeNan(), LeItem.Int(1) }, new[] { LeNan() }, 1, 0),
        new(32, "includes-string-case", "includes",
            new[] { LeItem.Str("a"), LeItem.Str("A") }, new[] { LeItem.Str("A") }, 1, 0),
        // iwReverseList (16692-16706).
        new(33, "reverse-stride-2", "reverse",
            new[] { LeItem.Int(1), LeItem.Int(2), LeItem.Int(3), LeItem.Int(4) },
            Array.Empty<LeItem>(), 2, 0),
        new(34, "reverse-stride-0", "reverse",
            new[] { LeItem.Int(1), LeItem.Int(2), LeItem.Int(3), LeItem.Int(4) },
            Array.Empty<LeItem>(), 0, 0),
        new(35, "reverse-stride-negative", "reverse",
            new[] { LeItem.Int(1), LeItem.Int(2), LeItem.Int(3) },
            Array.Empty<LeItem>(), -1, 0),
        new(36, "reverse-stride-1", "reverse",
            new[] { LeItem.Int(1), LeItem.Int(2), LeItem.Int(3) },
            Array.Empty<LeItem>(), 1, 0),
        new(37, "reverse-stride-whole", "reverse",
            new[] { LeItem.Int(1), LeItem.Int(2), LeItem.Int(3), LeItem.Int(4) },
            Array.Empty<LeItem>(), 4, 0),
        new(38, "reverse-bad-stride", "reverse",
            new[] { LeItem.Int(1), LeItem.Int(2), LeItem.Int(3), LeItem.Int(4) },
            Array.Empty<LeItem>(), 3, 0),
        new(39, "reverse-one", "reverse", new[] { LeItem.Int(7) }, Array.Empty<LeItem>(), 2, 0),
        new(40, "reverse-empty", "reverse", Array.Empty<LeItem>(), Array.Empty<LeItem>(), 2, 0),
        new(41, "reverse-mixed", "reverse",
            new[] { LeItem.Str("a"), LeItem.Int(1), LeItem.Vector(1f, 2f, 3f), LeItem.Float(2.5f) },
            Array.Empty<LeItem>(), 2, 0),
        // iwListRemoveElements (16708-16753).
        new(42, "remove-mode0-one-run", "remove",
            new[] { LeItem.Int(1), LeItem.Int(2), LeItem.Int(3), LeItem.Int(2), LeItem.Int(3), LeItem.Int(4) },
            new[] { LeItem.Int(2), LeItem.Int(3) }, -1, 0),
        new(43, "remove-mode0-count-1", "remove",
            new[] { LeItem.Int(2), LeItem.Int(3), LeItem.Int(2), LeItem.Int(3) },
            new[] { LeItem.Int(2), LeItem.Int(3) }, 1, 0),
        new(44, "remove-mode0-count-0", "remove",
            new[] { LeItem.Int(2), LeItem.Int(3), LeItem.Int(2), LeItem.Int(3) },
            new[] { LeItem.Int(2), LeItem.Int(3) }, 0, 0),
        new(45, "remove-mode0-tail", "remove",
            new[] { LeItem.Int(1), LeItem.Int(2), LeItem.Int(3), LeItem.Int(4) },
            new[] { LeItem.Int(3), LeItem.Int(4), LeItem.Int(5) }, -1, 0),
        new(46, "remove-mode0-longer-pattern", "remove",
            new[] { LeItem.Int(1), LeItem.Int(2), LeItem.Int(3) },
            new[] { LeItem.Int(1), LeItem.Int(2), LeItem.Int(3), LeItem.Int(4) }, -1, 0),
        new(47, "remove-mode0-overlapping", "remove",
            new[] { LeItem.Int(1), LeItem.Int(1), LeItem.Int(1) },
            new[] { LeItem.Int(1), LeItem.Int(1) }, -1, 0),
        new(48, "remove-mode0-count-spent", "remove",
            new[] { LeItem.Int(9), LeItem.Int(2), LeItem.Int(3), LeItem.Int(2), LeItem.Int(3) },
            new[] { LeItem.Int(2), LeItem.Int(3) }, 1, 0),
        new(49, "remove-mode1-count-1", "remove",
            new[] { LeItem.Int(1), LeItem.Int(2), LeItem.Int(3) },
            new[] { LeItem.Int(2) }, 1, 1),
        new(50, "remove-mode1-count-0", "remove",
            new[] { LeItem.Int(1), LeItem.Int(2), LeItem.Int(3) },
            new[] { LeItem.Int(2) }, 0, 1),
        new(51, "remove-mode1-all", "remove",
            new[] { LeItem.Int(1), LeItem.Int(2), LeItem.Int(3) },
            new[] { LeItem.Int(1), LeItem.Int(2), LeItem.Int(3) }, -1, 1),
        new(52, "remove-mode-negative-count", "remove",
            new[] { LeItem.Int(1), LeItem.Int(2), LeItem.Int(3) },
            new[] { LeItem.Int(9) }, -2, 1),
        new(53, "remove-empty-src", "remove",
            Array.Empty<LeItem>(), new[] { LeItem.Int(1) }, -1, 0),
        new(54, "remove-empty-elements", "remove",
            new[] { LeItem.Int(1), LeItem.Int(2) }, Array.Empty<LeItem>(), -1, 1),
        new(55, "remove-nan", "remove",
            new[] { LeNan(), LeItem.Int(1) }, new[] { LeNan() }, -1, 1),
        new(56, "remove-string-case", "remove",
            new[] { LeItem.Str("a"), LeItem.Str("A"), LeItem.Str("a") },
            new[] { LeItem.Str("a") }, -1, 1),
        // iwListRemoveDuplicates (16755-16758).
        new(57, "dupes-strings", "dupes",
            new[] { LeItem.Str("a"), LeItem.Str("b"), LeItem.Str("a"), LeItem.Str("c"), LeItem.Str("b") },
            Array.Empty<LeItem>(), 0, 0),
        new(58, "dupes-one", "dupes", new[] { LeItem.Int(7) }, Array.Empty<LeItem>(), 0, 0),
        new(59, "dupes-empty", "dupes", Array.Empty<LeItem>(), Array.Empty<LeItem>(), 0, 0),
        new(60, "dupes-mixed-types", "dupes",
            new[] { LeItem.Int(1), LeItem.Float(1.0f), LeItem.Str("1"), LeItem.Int(1) },
            Array.Empty<LeItem>(), 0, 0),
        new(61, "dupes-nan", "dupes",
            new[] { LeNan(), LeNan(), LeItem.Int(1) }, Array.Empty<LeItem>(), 0, 0),
        new(62, "dupes-vector", "dupes",
            new[] { LeItem.Vector(1f, 2f, 3f), LeItem.Vector(1f, 2f, 3f), LeItem.Vector(1f, 2f, 4f) },
            Array.Empty<LeItem>(), 0, 0),
        new(63, "dupes-nan-vector", "dupes",
            new[]
            {
                LeItem.Vector(float.NaN, 0f, 0f).Built(VectorNanSource),
                LeItem.Vector(float.NaN, 0f, 0f).Built(VectorNanSource),
                LeItem.Int(1),
            },
            Array.Empty<LeItem>(), 0, 0),
        // The empty-list answer and the unnamed type of iwMatchList
        // (16639-16643, 16664): the switch is never reached when a side is
        // empty, so a type that shouts does not shout there, and a type the
        // switch does not name answers 0 with no shout. The engine decides
        // these arms; the port does not mirror them.
        new(64, "match-two-empty-include", "match",
            Array.Empty<LeItem>(), Array.Empty<LeItem>(), -2, 0),
        new(65, "match-two-empty-head", "match",
            Array.Empty<LeItem>(), Array.Empty<LeItem>(), 0, 0),
        new(66, "match-two-empty-regex", "match",
            Array.Empty<LeItem>(), Array.Empty<LeItem>(), 2, 0),
        new(67, "match-two-empty-unnamed", "match",
            Array.Empty<LeItem>(), Array.Empty<LeItem>(), 9, 0),
        new(68, "match-one-empty-include", "match",
            Array.Empty<LeItem>(), new[] { LeItem.Int(1) }, -2, 0),
        new(69, "match-one-empty-head", "match",
            Array.Empty<LeItem>(), new[] { LeItem.Int(1) }, 0, 0),
        new(70, "match-one-empty-count", "match",
            Array.Empty<LeItem>(), new[] { LeItem.Int(1) }, 3, 0),
        new(71, "match-one-empty-count-regex", "match",
            Array.Empty<LeItem>(), new[] { LeItem.Int(1) }, 4, 0),
        new(72, "match-unnamed-type", "match",
            new[] { LeItem.Int(1), LeItem.Int(2) },
            new[] { LeItem.Int(1), LeItem.Int(2) }, 9, 0),
        // The boundary of the early return itself: 16641 reads `matchType <= 1`,
        // so a tail match on two empty lists answers 1 while a regex match
        // (case 66) answers 0. Case 65 pins 0 and case 66 pins 2; this pins 1.
        new(73, "match-two-empty-tail", "match",
            Array.Empty<LeItem>(), Array.Empty<LeItem>(), 1, 0),
        new(74, "match-two-empty-count", "match",
            Array.Empty<LeItem>(), Array.Empty<LeItem>(), 3, 0),
        new(75, "match-two-empty-count-regex", "match",
            Array.Empty<LeItem>(), Array.Empty<LeItem>(), 4, 0),
        new(76, "match-include-same", "match",
            new[] { LeItem.Int(1), LeItem.Int(2) },
            new[] { LeItem.Int(1), LeItem.Int(2) }, -2, 0),
    };

    private static string RunListMatchEdit(string revision, bool yengine)
    {
        string values = RunListValues(revision, yengine);
        string shouts = RunShoutWakes(revision, yengine);
        var sb = new StringBuilder();
        Line(sb, "pin " + revision);
        Line(sb, "engine InWorldz.Phlox");
        Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(BuildListMatchEditScript()))));
        Line(sb, "shoutscript " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(ShoutScript()))));
        sb.Append(values);
        sb.Append(shouts);
        return sb.ToString();
    }

    /// <summary>
    /// The value cases, one script: every case in <c>state_entry</c>, each behind
    /// a marker line the tool reads to tell whose debug-channel shout belongs to
    /// which case, then the answer. An integer call says one line; a list call
    /// says its count and then one line per element with the entry type and the
    /// <c>llList2String</c> text. The run stops when the sentinel arrives, and a
    /// case whose lines are not the ones expected stops it.
    /// </summary>
    private static string RunListValues(string revision, bool yengine)
    {
        string script = BuildListMatchEditScript();
        using var h = new SchedulerHarness(withYEngine: yengine);
        RequireEngines(h, yengine);
        UUID item = h.RezScript(script);
        var tap = new EventTap(h, item);
        if (!tap.PumpUntil(
                () => tap.Finished(SupportedEventList.Events.STATE_ENTRY) && h.Said.Contains("lme done"), Cap))
            throw new InvalidOperationException("the list cases did not finish state_entry: " + h.Diagnose(item));
        if (h.RunStateOf(item) != "Waiting" && h.RunStateOf(item) != "Sleeping")
            throw new InvalidOperationException("the list script is " + h.RunStateOf(item));

        (int Channel, string Message)[] said = h.SaidOn.ToArray();
        var sb = new StringBuilder();
        sb.Append("section values\n");
        Line(sb, "nan-source " + Hex(Encoding.UTF8.GetBytes(NanSource)));
        Line(sb, "nan-vector " + Hex(Encoding.UTF8.GetBytes(VectorNanSource)));
        int cursor = 0;
        foreach (LeCase c in ListMatchEditCases)
        {
            int index = Next(said, ref cursor);
            if (said[index].Channel != 0 || said[index].Message != $"case {c.N} go")
                throw new InvalidOperationException($"case {c.N} has no marker: '{said[index].Message}'");
            string? shout = null;
            while (cursor < said.Length && said[cursor].Channel != 0)
            {
                if (shout != null)
                    throw new InvalidOperationException($"case {c.N} shouted twice");
                if (said[cursor].Channel != 0x7FFFFFFF)
                    throw new InvalidOperationException(
                        $"case {c.N} said on channel {said[cursor].Channel}: '{said[cursor].Message}'");
                shout = said[cursor].Message;
                cursor++;
            }

            Line(sb, $"case {c.N} {c.Name}");
            Line(sb, $"case {c.N} in {Call(c)}");
            Line(sb, $"case {c.N} shout {(shout == null ? "-" : Hex(Encoding.UTF8.GetBytes(shout)))}");
            bool list = c.Kind is "reverse" or "remove" or "dupes";
            int index2 = Next(said, ref cursor);
            string[] head = Part(said[index2].Message, 4);
            if (said[index2].Channel != 0 || head[0] != "case" || head[1] != c.N.ToString(CultureInfo.InvariantCulture))
                throw new InvalidOperationException($"case {c.N} has no answer line: '{said[index2].Message}'");
            if (!list)
            {
                if (head[2] != "v" || !int.TryParse(head[3], out int value))
                    throw new InvalidOperationException($"case {c.N} is not a value line: '{said[index2].Message}'");
                Line(sb, $"case {c.N} out {value}");
                continue;
            }

            if (head[2] != "count" || !int.TryParse(head[3], out int count) || count < 0)
                throw new InvalidOperationException($"case {c.N} has no count line: '{said[index2].Message}'");
            Line(sb, $"case {c.N} out {count}");
            for (int e = 0; e < count; e++)
            {
                int at = Next(said, ref cursor);
                string[] fields = Part(said[at].Message, 6);
                if (said[at].Channel != 0 || fields[0] != "case" || fields[1] != c.N.ToString(CultureInfo.InvariantCulture)
                    || fields[2] != "elem" || fields[3] != e.ToString(CultureInfo.InvariantCulture)
                    || fields[4].Length != 1 || fields[4][0] < '0' || fields[4][0] > '6')
                    throw new InvalidOperationException(
                        $"case {c.N} elem {e} is not an elem line: '{said[at].Message}'");
                Line(sb, $"case {c.N} elem {e} {fields[4]} {HexOrDash(fields[5])}");
            }
        }

        int last = Next(said, ref cursor);
        if (said[last].Channel != 0 || said[last].Message != "lme done" || cursor != said.Length)
            throw new InvalidOperationException(
                $"the values run ends with '{said[last].Message}' and {said.Length - cursor} lines left, not the sentinel");
        return sb.ToString();
    }

    /// <summary>
    /// The four shouting calls with the chat throttle on and the engine clock
    /// frozen (LSLSystemAPI.ScriptShoutError 269-272): each runs alone in a
    /// <c>listen</c> handler and says nothing, so the wake the handler leaves is
    /// the shout's own 15 ms and no say blots it. The tool reads that wake, the
    /// run state, and the debug-channel text, then moves the clock past it and
    /// drives the last line, which the script answers only if it kept running.
    /// </summary>
    private static string RunShoutWakes(string revision, bool yengine)
    {
        bool frozen = true;
        ulong now = (ulong)Environment.TickCount64;
        InWorldz.Phlox.Util.Clock.SetSourceForTesting(() => frozen ? now : (ulong)Environment.TickCount64);
        try
        {
            using var h = new SchedulerHarness(withYEngine: yengine);
            RequireEngines(h, yengine);
            h.Engine.ListenManager.MaxListenEventsPerSecond = 0;
            UUID item = h.RezScript(ShoutScript());
            var tap = new EventTap(h, item);
            if (!tap.PumpUntil(() => h.RunStateOf(item) == "Waiting", Cap))
                throw new InvalidOperationException("the shout script never started: " + h.Diagnose(item));

            var sb = new StringBuilder();
            sb.Append("section shouts\n");
            foreach (var (line, name) in ShoutLines)
            {
                int before = h.SaidOn.Count(s => s.Channel == 0x7FFFFFFF);
                Drive(h, line);
                if (!tap.PumpUntil(() => h.SaidOn.Count(s => s.Channel == 0x7FFFFFFF) > before
                        || h.RunStateOf(item) == "Sleeping", Cap))
                    throw new InvalidOperationException($"{name} never shouted: " + h.Diagnose(item));
                int debugged = h.SaidOn.Count(s => s.Channel == 0x7FFFFFFF);
                if (debugged != before + 1)
                    throw new InvalidOperationException(
                        $"{name} made {debugged - before} debug-channel lines, not one");
                var state = (RuntimeState)h.StateOf(item);
                ulong wake = state.NextWakeup - InWorldz.Phlox.Util.Clock.Now;
                // The driving line and the script's own lines sit in the same
                // list, so the shout is the last debug-channel one, not the last
                // line at that index.
                string lastShout = h.SaidOn
                    .Where(s => s.Channel == 0x7FFFFFFF)
                    .Last()
                    .Message;
                if (h.RunStateOf(item) != "Sleeping")
                    throw new InvalidOperationException($"{name} left the script {h.RunStateOf(item)}");
                if (wake != 15)
                    throw new InvalidOperationException($"{name} woke in {wake} ms, not 15");
                Line(sb, $"shout {name}");
                Line(sb, $"shout {name} text {Hex(Encoding.UTF8.GetBytes(lastShout))}");
                Line(sb, $"shout {name} wake {wake}");
                Line(sb, $"shout {name} runstate Sleeping");
                now += 15;
                if (!tap.PumpUntil(() => h.RunStateOf(item) == "Waiting", Cap))
                    throw new InvalidOperationException($"{name} did not wake: " + h.Diagnose(item));
            }

            // The script is still running: it answers a line that says nothing.
            Drive(h, "d:done");
            if (!tap.PumpUntil(() => CountSaid(h, "shout done") == 1, Cap))
                throw new InvalidOperationException("the shout script stopped running: " + h.Diagnose(item));
            Line(sb, "shout script kept running yes");
            return sb.ToString();
        }
        finally
        {
            frozen = false;
            InWorldz.Phlox.Util.Clock.SetSourceForTesting(null);
        }
    }

    /// <summary>
    /// The four calls the shout run drives, each on its own line of chat: the
    /// three <c>iwMatchList</c> types that shout and the <c>iwReverseList</c>
    /// stride that does not divide.
    /// </summary>
    private static readonly (string Line, string Name)[] ShoutLines =
    {
        ("d:m2", "match-regex"),
        ("d:m3", "match-count"),
        ("d:m4", "match-count-regex"),
        ("d:rs", "reverse-stride"),
    };

    private static string ShoutScript() =>
        "default\n{\n"
        + "    state_entry() {\n        llListen(7, \"\", NULL_KEY, \"\");\n    }\n"
        + "    listen(integer c, string n, key k, string m) {\n"
        + "        if (m == \"d:m2\") { iwMatchList([1, 2], [1, 2], 2); }\n"
        + "        else if (m == \"d:m3\") { iwMatchList([1, 2], [1, 2], 3); }\n"
        + "        else if (m == \"d:m4\") { iwMatchList([1, 2], [1, 2], 4); }\n"
        + "        else if (m == \"d:rs\") { iwReverseList([1, 2, 3, 4], 3); }\n"
        + "        else if (m == \"d:done\") { llSay(0, \"shout done\"); }\n"
        + "    }\n"
        + "}\n";

    /// <summary>The call one case makes, as the fixture's typed tokens.</summary>
    private static string Call(LeCase c) => c.Kind switch
    {
        "match" => $"match {Items(c.A)} {Items(c.B)} i{c.P}",
        "includes" => $"includes {Items(c.A)} {Items(c.B)} i{c.P}",
        "reverse" => $"reverse {Items(c.A)} i{c.P}",
        "remove" => $"remove {Items(c.A)} {Items(c.B)} i{c.P} i{c.Q}",
        "dupes" => $"dupes {Items(c.A)}",
        _ => throw new InvalidOperationException("unknown case kind " + c.Kind),
    };

    /// <summary>
    /// The fixture tokens: <c>i&lt;decimal&gt;</c>, <c>s&lt;hex UTF-8&gt;</c>,
    /// <c>f&lt;8 hex digits of the f32 bits&gt;</c>,
    /// <c>v&lt;three 8-digit bit groups&gt;</c> and
    /// <c>q&lt;four 8-digit bit groups&gt;</c>. An element built from LSL
    /// source records the value it holds, so the token is the same as the
    /// literal's; the <c>nan-source</c> and <c>nan-vector</c> header lines
    /// carry the source the tool wrote.
    /// </summary>
    private static string Items(LeItem[] items)
        => items.Length == 0
            ? "-"
            : string.Join(",", items.Select(i => i.Kind switch
            {
                "int" => "i" + i.Number.ToString(CultureInfo.InvariantCulture),
                "float" => "f" + Bits(i.Components[0]),
                "vector" => "v" + string.Concat(i.Components.Select(Bits)),
                "quat" => "q" + string.Concat(i.Components.Select(Bits)),
                _ => "s" + (i.Text.Length == 0 ? "-" : Hex(Encoding.UTF8.GetBytes(i.Text))),
            }));

    /// <summary>
    /// One LSL script that makes every case in <c>state_entry</c> and says the
    /// answer. The script is generated from the case data, so the recorded
    /// <c>in</c> tokens are exactly what the engine was passed.
    /// </summary>
    private static string BuildListMatchEditScript()
    {
        var sb = new StringBuilder();
        sb.Append("default\n{\n    state_entry()\n    {\n");
        sb.Append("        list r;\n        integer i;\n        integer v;\n");
        foreach (LeCase c in ListMatchEditCases)
        {
            sb.Append("        llSay(0, \"case ").Append(c.N.ToString(CultureInfo.InvariantCulture)).Append(" go\");\n");
            string tag = c.N.ToString(CultureInfo.InvariantCulture);
            if (c.Kind is "reverse" or "remove" or "dupes")
            {
                sb.Append("        r = ").Append(Expression(c)).Append(";\n");
                sb.Append("        llSay(0, \"case ").Append(tag)
                  .Append(" count \" + (string)llGetListLength(r));\n");
                sb.Append("        for (i = 0; i < llGetListLength(r); i++)\n        {\n");
                sb.Append("            llSay(0, \"case ").Append(tag)
                  .Append(" elem \" + (string)i + \" \" + (string)llGetListEntryType(r, i) + \" \" + llList2String(r, i));\n");
                sb.Append("        }\n");
            }
            else
            {
                sb.Append("        v = ").Append(ValueExpression(c)).Append(";\n");
                sb.Append("        llSay(0, \"case ").Append(tag).Append(" v \" + (string)v);\n");
            }
        }
        sb.Append("        llSay(0, \"lme done\");\n");
        sb.Append("    }\n}\n");
        return sb.ToString();
    }

    /// <summary>The list the case builds.</summary>
    private static string Expression(LeCase c) => c.Kind switch
    {
        "reverse" => $"iwReverseList({LslList(c.A)}, {c.P})",
        "remove" => $"iwListRemoveElements({LslList(c.A)}, {LslList(c.B)}, {c.P}, {c.Q})",
        "dupes" => $"iwListRemoveDuplicates({LslList(c.A)})",
        _ => throw new InvalidOperationException("unknown case kind " + c.Kind),
    };

    /// <summary>The integer the case's call returns.</summary>
    private static string ValueExpression(LeCase c) => c.Kind switch
    {
        "match" => $"iwMatchList({LslList(c.A)}, {LslList(c.B)}, {c.P})",
        "includes" => $"iwListIncludesElements({LslList(c.A)}, {LslList(c.B)}, {c.P})",
        _ => throw new InvalidOperationException("unknown case kind " + c.Kind),
    };

    private static string LslList(LeItem[] items)
        => items.Length == 0
            ? "[]"
            : "[" + string.Join(", ", items.Select(LeLslItem)) + "]";

    /// <summary>
    /// One element as LSL. An element the case built from source is written as
    /// that source; every other kind is a literal. A non-finite component with
    /// no source would lex as the word "NaN" or "Infinity", which is not a
    /// literal, so it stops the run rather than writing one.
    /// </summary>
    private static string LeLslItem(LeItem i)
    {
        if (i.Source.Length > 0)
            return i.Source;
        return i.Kind switch
        {
            "int" => i.Number.ToString(CultureInfo.InvariantCulture),
            "float" => LeFloatLit(i.Components[0]),
            "vector" => "<" + string.Join(", ", i.Components.Select(LeFloatLit)) + ">",
            "quat" => "<" + string.Join(", ", i.Components.Select(LeFloatLit)) + ">",
            _ => LslString(i.Text),
        };
    }

    /// <summary>
    /// A float literal the grammar takes as a FLOAT_LITERAL. The round-trip form
    /// of a whole number is "1", which lexes as an INTEGER_LITERAL, so it gains
    /// the fraction the rule needs.
    /// </summary>
    private static string LeFloatLit(float value)
    {
        if (!float.IsFinite(value))
            throw new InvalidOperationException(
                $"{value} has no LSL literal; the case must build it from source");
        string text = value.ToString("R", CultureInfo.InvariantCulture);
        return text.IndexOf('.') < 0 && text.IndexOf('E') < 0 && text.IndexOf('e') < 0
            ? text + ".0"
            : text;
    }
}
