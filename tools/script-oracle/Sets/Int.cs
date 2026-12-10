// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// int.txt: P4.F1.2's conversion cases (Q336): one llSay line per case, the
// case name and the integer text of (string)(expr), for llFloor, llCeil,
// llRound and llModPow. int.lsl is the script and int-cases.txt the name and
// expression of every line, from the same list. The Rust compare replays each
// case on the Ferroan engine and reads the same text back.

namespace Ferroan.ScriptOracle;

internal static partial class Program
{
    private sealed class IntSet : RecordingSet
    {
        public override string Name => "int";

        public override string Record(string revision, bool yengine) => RunIntValues(revision, yengine);

        public override IEnumerable<(string Name, string Text)> Inputs =>
            new[] { ("int.lsl", IntScript()), ("int-cases.txt", IntCasesText()) };
    }

    // ── Integer conversion and modular power (P4.F1.2) ────────────────────────

    // The P4.F1.2 conversion cases (Q336), from the pure-function plan's F1.2
    // row: llFloor, llCeil and llRound of 0, of 2.5, of -2.5, of a value just
    // inside each integer bound, of 2147483648, of -2147483649, of NaN, and of
    // both infinities; llModPow of a normal triple, of exponent 0, of a
    // negative exponent, of a negative base, of a base at or above the
    // modulus, of modulus 1, of the widest modulus, and of a long exponent.
    // Each line says the case name and (string)(expr); the four all answer an
    // integer, so the text is the integer form.
    //
    // NaN, +infinity and -infinity are made at run time, not written as
    // literals: the pin's Phlox compiler cannot compile a float literal that
    // saturates to an infinity (TB253), so llSqrt(-1.0) is the NaN,
    // llPow(0.0,-1.0) the +infinity and 0.0 - llPow(0.0,-1.0) the -infinity.
    // The two integer-argument cases pin the argument narrowing: the integer
    // 2147483647 widens to 2147483648.0f, and all three conversions answer
    // -2147483648 for it. The literal -2147483649.0 is not a float and becomes
    // -2147483648.0f, so that case records the literal rounding;
    // -2147483904.0, the next float below -2^31, is the one that crosses
    // LslConvert.FloatToInteger's lower bound (LslConvert.cs 22-27). The zero
    // of every `0.0` literal is the first script's +0.0 once compiled
    // (TB255's pool dedup), and the conversion answers 0 for either sign.
    private static readonly (string Name, string Expr)[] IntCases =
    {
        ("floor_zero", "llFloor(0.0)"),
        ("floor_two_half", "llFloor(2.5)"),
        ("floor_neg_two_half", "llFloor(-2.5)"),
        ("floor_just_under_top", "llFloor(2147483520.0)"),
        ("floor_top", "llFloor(2147483648.0)"),
        ("floor_bottom", "llFloor(-2147483648.0)"),
        ("floor_below_bottom", "llFloor(-2147483904.0)"),
        ("floor_neg_2147483649", "llFloor(-2147483649.0)"),
        ("floor_nan", "llFloor(llSqrt(-1.0))"),
        ("floor_pos_inf", "llFloor(llPow(0.0,-1.0))"),
        ("floor_neg_inf", "llFloor(0.0 - llPow(0.0,-1.0))"),
        ("floor_int_max", "llFloor(2147483647)"),
        ("floor_int_min", "llFloor(-2147483648)"),
        ("ceil_zero", "llCeil(0.0)"),
        ("ceil_two_half", "llCeil(2.5)"),
        ("ceil_neg_two_half", "llCeil(-2.5)"),
        ("ceil_just_under_top", "llCeil(2147483520.0)"),
        ("ceil_top", "llCeil(2147483648.0)"),
        ("ceil_bottom", "llCeil(-2147483648.0)"),
        ("ceil_below_bottom", "llCeil(-2147483904.0)"),
        ("ceil_neg_2147483649", "llCeil(-2147483649.0)"),
        ("ceil_nan", "llCeil(llSqrt(-1.0))"),
        ("ceil_pos_inf", "llCeil(llPow(0.0,-1.0))"),
        ("ceil_neg_inf", "llCeil(0.0 - llPow(0.0,-1.0))"),
        ("ceil_int_max", "llCeil(2147483647)"),
        ("ceil_int_min", "llCeil(-2147483648)"),
        ("round_zero", "llRound(0.0)"),
        ("round_two_half", "llRound(2.5)"),
        ("round_neg_two_half", "llRound(-2.5)"),
        ("round_half", "llRound(0.5)"),
        ("round_neg_half", "llRound(-0.5)"),
        ("round_three_half", "llRound(3.5)"),
        ("round_two_four", "llRound(2.4)"),
        ("round_two_six", "llRound(2.6)"),
        ("round_neg_two_four", "llRound(-2.4)"),
        ("round_just_under_top", "llRound(2147483520.0)"),
        ("round_top", "llRound(2147483648.0)"),
        ("round_bottom", "llRound(-2147483648.0)"),
        ("round_below_bottom", "llRound(-2147483904.0)"),
        ("round_neg_2147483649", "llRound(-2147483649.0)"),
        ("round_nan", "llRound(llSqrt(-1.0))"),
        ("round_pos_inf", "llRound(llPow(0.0,-1.0))"),
        ("round_neg_inf", "llRound(0.0 - llPow(0.0,-1.0))"),
        ("round_int_max", "llRound(2147483647)"),
        ("modpow_normal", "llModPow(2,10,1000)"),
        ("modpow_exp_zero", "llModPow(5,0,7)"),
        ("modpow_exp_neg", "llModPow(5,-1,7)"),
        ("modpow_neg_base", "llModPow(-3,1,5)"),
        ("modpow_neg_base_pow", "llModPow(-3,3,5)"),
        ("modpow_base_ge_mod", "llModPow(7,1,5)"),
        ("modpow_mod_one", "llModPow(123,456,1)"),
        ("modpow_wide_mod", "llModPow(2147483646,2,2147483647)"),
        ("modpow_big_exp", "llModPow(2,31,1000000007)"),
    };

    /// <summary>The F1.2 script: one llSay line per case, in list order.</summary>
    private static string IntScript()
    {
        var sb = new StringBuilder();
        sb.Append("default\n{\n    state_entry()\n    {\n");
        foreach (var (name, expr) in IntCases)
        {
            sb.Append("        llSay(0, \"").Append(name).Append(" \" + (string)(").Append(expr).Append("));\n");
        }
        sb.Append("    }\n}\n");
        return sb.ToString();
    }

    /// <summary>int-cases.txt: the case name and expression of every said line, tab separated.</summary>
    private static string IntCasesText()
    {
        var sb = new StringBuilder();
        foreach (var (name, expr) in IntCases)
        {
            sb.Append(name).Append('\t').Append(expr).Append('\n');
        }
        return sb.ToString();
    }

    // ── The P4.F1.2 conversion cases ──────────────────────────────────────────

    private static string RunIntValues(string revision, bool yengine) =>
        RunSaidCases(revision, yengine, "int", IntScript(), IntCases.Length);
}
