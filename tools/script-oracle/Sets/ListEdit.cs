// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// list-edit.txt: P4.F2.2's structural list edits (Q355). One llSay line per
// case, the case name and the (string) text of the result, for llList2List,
// llDeleteSubList, llListInsertList, llListReplaceList, llList2ListStrided,
// llList2ListSlice and osOldList2ListStrided: forty-two cases on the same
// seven-element mixed-type list and the five *_empty_src cases on the empty
// list or an empty insert source. list-edit.lsl is the script and
// list-edit-cases.txt the name and expression of every line, from the same
// case list. The run is the said-case run's (RunSaidCases in Program.cs): the
// tool asserts the count, the channel and the script's Waiting state after a
// fixed window. The Rust compare in
// crates/ferroan-scripting/tests/list_edit.rs replays each installed case on
// the Ferroan engine and reads the same text back; the nine
// osOldList2ListStrided cases stay in the recording as recorded-but-pending
// until the ossl routing (Q418) lands — the review round of 9 December
// dropped the os* half of the row (docs/found/Q355.md) — and that row's
// compare replays them.

namespace Ferroan.ScriptOracle;

internal static partial class Program
{
    private sealed class ListEditSet : RecordingSet
    {
        public override string Name => "list-edit";

        public override string Record(string revision, bool yengine) =>
            RunSaidCases(revision, yengine, "list-edit", ListEditScript(), ListEditCases.Length);

        public override IEnumerable<(string Name, string Text)> Inputs =>
            new[]
            {
                ("list-edit.lsl", ListEditScript()),
                ("list-edit-cases.txt", ListEditCasesText()),
            };
    }

    // ── Structural list edits (P4.F2.2) ──────────────────────────────────────

    // The P4.F2.2 cases (Q355), from the pure-function plan's F2.2 row:
    // llList2List and llDeleteSubList with a normal range, a negative end
    // and an inverted range; llListInsertList at 0, at -1, past the end and
    // past the beginning; llListReplaceList normal, inverted, with an end
    // still negative after the length was added once, with an end or both
    // ends past the length and with the widest integer as the end;
    // llList2ListStrided with a start past end, with stride 0, with a
    // negative end, with a start still negative after the length was added
    // once and with an end past the length;
    // llList2ListSlice of the five ranges the comment at LSLSystemAPI.cs
    // 16307-16309 names, plus a slice_index outside the stride at both ends
    // and a stride of 0; osOldList2ListStrided with a start past end so the
    // two-pass order is visible, the stride counted from index 0, stride 0,
    // a negative stride, equal ends, an end past the length, both ends past
    // the length and negative indexes inside it. The last groups' extra
    // cases come from the mutation exercise (docs/found/Q355.md): each
    // names a clamp or normalisation of the pin that no earlier case
    // reaches, so a port that dropped it would still match the recording.
    // The five empty-source cases come from the first-pass review fix round
    // of 9 December: the pin answers a null or empty source with a new
    // empty list (llList2List 16100, llList2ListStrided 16218 and
    // llList2ListSlice 16313), deletes nothing from one (llDeleteSubList's
    // loop, guard 16111), and returns the destination for an empty source
    // (llListInsertList 16231 — the engine clones it, the same value under
    // LSL's immutable lists), and no earlier case reached those answers.
    // Every case runs on the seven-element list [1, 2.5, "x", <4,5,6>,
    // 7.5, "z", 8] except those five, said with (string), which on both
    // engines is the elements' string forms concatenated: an int decimal,
    // a float six digits, a string as it is, a vector "<x.000000,
    // y.000000, z.000000>" (Encoding.cs 128-160, LSLList.cs 437-463,
    // Interpreter.Actions.cs 1402-1412). Types and order are exact: an int
    // that became a float or an element that moved changes the text.
    private const string ListEditBase = "[1, 2.5, \"x\", <4,5,6>, 7.5, \"z\", 8]";

    private static readonly (string Name, string Expr)[] ListEditCases =
    {
        ("l2l_normal", $"llList2List({ListEditBase}, 1, 3)"),
        ("l2l_neg_end", $"llList2List({ListEditBase}, 1, -2)"),
        ("l2l_inverted", $"llList2List({ListEditBase}, 4, 1)"),
        ("l2l_neg_start", $"llList2List({ListEditBase}, -3, -1)"),
        ("dsl_normal", $"llDeleteSubList({ListEditBase}, 2, 4)"),
        ("dsl_neg_end", $"llDeleteSubList({ListEditBase}, 1, -3)"),
        ("dsl_inverted", $"llDeleteSubList({ListEditBase}, 4, 1)"),
        ("ins_zero", $"llListInsertList({ListEditBase}, [0.5], 0)"),
        ("ins_neg_one", $"llListInsertList({ListEditBase}, [0.5], -1)"),
        ("ins_past_end", $"llListInsertList({ListEditBase}, [0.5], 9)"),
        ("ins_past_begin", $"llListInsertList({ListEditBase}, [0.5], -10)"),
        ("rep_normal", $"llListReplaceList({ListEditBase}, [9.5], 2, 3)"),
        ("rep_inverted", $"llListReplaceList({ListEditBase}, [\"r\"], 4, 1)"),
        // The negative end normalises to 4, so the replacement is [1, 9.5,
        // z, 8]; without the normalisation the inverted branch would say
        // [1, 9.5].
        ("rep_neg_end", $"llListReplaceList({ListEditBase}, [9.5], 1, -3)"),
        // An inverted range whose end is still negative after the length
        // was added once: the kept head starts at 0, not at end + 1.
        ("rep_inverted_neg", $"llListReplaceList({ListEditBase}, [\"r\"], 4, -10)"),
        // The end is past the length, so the tail after the source is
        // empty: [1, 2.5, x, <4,5,6>, 7.5, 9.5].
        ("rep_past_end", $"llListReplaceList({ListEditBase}, [9.5], 5, 9)"),
        // Both past the length: the head is the whole destination and the
        // source is appended, [1, 2.5, x, <4,5,6>, 7.5, z, 8, 9.5].
        ("rep_start_past", $"llListReplaceList({ListEditBase}, [9.5], 9, 12)"),
        // An inverted range whose start is past the length: the kept head
        // runs to the length, x, <4,5,6>, 7.5, z, 8, then the source.
        ("rep_inverted_past", $"llListReplaceList({ListEditBase}, [\"r\"], 9, 1)"),
        // The same with the widest integer as the end: the pin's guard
        // answers the tail bound from the length, so the tail is empty and
        // end + 1 is never computed. A port without the guard would wrap
        // end + 1 to the most negative integer, take the max with the
        // insert point and repeat the tail from there.
        ("rep_end_intmax", $"llListReplaceList({ListEditBase}, [9.5], 2, 2147483647)"),
        ("str_start_past", $"llList2ListStrided({ListEditBase}, 8, 2, 2)"),
        ("str_stride_zero", $"llList2ListStrided({ListEditBase}, 0, 6, 0)"),
        ("str_off_multiple", $"llList2ListStrided({ListEditBase}, 1, 5, 2)"),
        // The negative end normalises to 5, so the multiples of 2 in
        // [1, 5] are 2 and 4: x and 7.5.
        ("str_neg_end", $"llList2ListStrided({ListEditBase}, 1, -2, 2)"),
        // A start still negative after the length was added once: the
        // first multiple is clamped up from -3 to 0, so the walk is
        // 0, 2, 4, 6.
        ("str_neg_start_past", $"llList2ListStrided({ListEditBase}, -10, 6, 2)"),
        // The end past the length: the walk stops at the last element,
        // so 0, 2, 4, 6.
        ("str_past_end", $"llList2ListStrided({ListEditBase}, 0, 9, 2)"),
        ("slice_0", $"llList2ListSlice({ListEditBase}, 0, -1, 3, 0)"),
        ("slice_1", $"llList2ListSlice({ListEditBase}, 0, -1, 3, 1)"),
        ("slice_2", $"llList2ListSlice({ListEditBase}, 1, -1, 3, 1)"),
        ("slice_neg", $"llList2ListSlice({ListEditBase}, 2, -1, 3, -1)"),
        ("slice_inverted", $"llList2ListSlice({ListEditBase}, 4, 2, 1, 0)"),
        ("slice_out_high", $"llList2ListSlice({ListEditBase}, 0, -1, 3, 3)"),
        ("slice_out_low", $"llList2ListSlice({ListEditBase}, 0, -1, 3, -4)"),
        // A stride of 0 is taken as 1, so every element of the range is
        // taken: the whole list.
        ("slice_stride_zero", $"llList2ListSlice({ListEditBase}, 0, -1, 0, 0)"),
        // The empty-source cases: the pin's null-or-empty answers, which
        // the handlers state as their early returns.
        ("l2l_empty_src", $"llList2List([], 1, 3)"),
        ("dsl_empty_src", $"llDeleteSubList([], 2, 4)"),
        ("ins_empty_src", $"llListInsertList({ListEditBase}, [], 0)"),
        ("str_empty_src", $"llList2ListStrided([], 0, 6, 2)"),
        ("slice_empty_src", $"llList2ListSlice([], 0, -1, 3, 0)"),
        ("old_twopass", $"osOldList2ListStrided({ListEditBase}, 5, 1, 2)"),
        ("old_stride_zero_based", $"osOldList2ListStrided({ListEditBase}, 1, 5, 2)"),
        ("old_stride_zero", $"osOldList2ListStrided({ListEditBase}, 0, 6, 0)"),
        ("old_neg_stride", $"osOldList2ListStrided({ListEditBase}, 0, 4, -2)"),
        ("old_equal_ends", $"osOldList2ListStrided({ListEditBase}, 2, 2, 3)"),
        // The end past the length trims to it: the pass is [2, 7) and the
        // multiples of 2 in it are 2, 4 and 6.
        ("old_past_end", $"osOldList2ListStrided({ListEditBase}, 2, 9, 2)"),
        // Both past the length: they trim to equal ends, which selects
        // every multiple of the stride in the whole list.
        ("old_both_past", $"osOldList2ListStrided({ListEditBase}, 9, 12, 2)"),
        // A negative start inside the length: -2 + 7 = 5, and 5 is past
        // the end 4, so the two passes run [0, 4) then [5, 7).
        ("old_neg_index", $"osOldList2ListStrided({ListEditBase}, -2, 4, 2)"),
        // The same for the end: -1 + 7 = 6, and the single pass is
        // [1, 6) with the multiples 2 and 4.
        ("old_neg_end", $"osOldList2ListStrided({ListEditBase}, 1, -1, 2)"),
    };

    /// <summary>The F2.2 script: one llSay line per case, in list order.</summary>
    private static string ListEditScript()
    {
        var sb = new StringBuilder();
        sb.Append("default\n{\n    state_entry()\n    {\n");
        foreach (var (name, expr) in ListEditCases)
        {
            sb.Append("        llSay(0, \"").Append(name).Append(" \" + (string)(").Append(expr).Append("));\n");
        }
        sb.Append("    }\n}\n");
        return sb.ToString();
    }

    /// <summary>list-edit-cases.txt: the case name and expression of every said line, tab separated.</summary>
    private static string ListEditCasesText()
    {
        var sb = new StringBuilder();
        foreach (var (name, expr) in ListEditCases)
        {
            sb.Append(name).Append('\t').Append(expr).Append('\n');
        }
        return sb.ToString();
    }
}
