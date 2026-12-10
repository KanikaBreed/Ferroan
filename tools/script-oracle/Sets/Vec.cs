// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// vec.txt: P4.F1.3's vector cases (Q337, the ll half): one llSay line per case,
// the case name and the answer in the exact text of the script's own F and V
// functions (sign, 24-bit significand, power of two). vec.lsl is the script and
// vec-cases.txt the name and expression of every line, from the same list. The
// Rust compare in crates/ferroan-scripting/tests/vec_len.rs replays each case on
// the Ferroan engine and reads the same text back.

namespace Ferroan.ScriptOracle;

internal static partial class Program
{
    private sealed class VecSet : RecordingSet
    {
        public override string Name => "vec";

        public override string Record(string revision, bool yengine) =>
            RunSaidCases(revision, yengine, "vec", ExactScript(VecCases), VecCases.Length);

        public override IEnumerable<(string Name, string Text)> Inputs =>
            new[] { ("vec.lsl", ExactScript(VecCases)), ("vec-cases.txt", CasesText(VecCases)) };
    }

    // ── Vector length, normalization and distance (P4.F1.3) ──────────────────

    // The P4.F1.3 cases (Q337): llVecMag, llVecNorm and llVecDist
    // (LSLSystemAPI.cs 1385-1387), one-line calls into OpenMetaverse's Vector3
    // (libopenmetaverse a3596616c1, Vector3.cs 194-204, 717-730, 816-846).
    // On this x64 host Length and Normalize take their SSE4.1 paths. The cases
    // pin what those paths do to the last bit: the DPPS dot product
    // (vecmag_rounding is one ulp under the double-precision length),
    // Normalize dividing by the root rather than multiplying by its
    // reciprocal (vecnorm_divide differs between the two in two lanes), its
    // 1e-6f cut-off on either side, a NaN component answering the zero
    // vector, an infinite one answering NaN in its own lane, an overflowing
    // dot product answering zeros, float overflow and underflow of the
    // squares, and a negative zero kept through the division. NaN and the
    // infinities are made at run time (TB253), and so is the negative zero:
    // -1.0 * llSqrt(0.0), because the pin's constant pool gives every 0.0
    // literal one sign.
    private const string Nan = "llSqrt(-1.0)";
    private const string Inf = "llPow(0.0,-1.0)";
    private const string NegZero = "(-1.0 * llSqrt(0.0))";

    private static readonly (string Name, string Expr)[] VecCases =
    {
        ("vecmag_zero", "F(llVecMag(<0.0,0.0,0.0>))"),
        ("vecmag_345", "F(llVecMag(<3.0,4.0,0.0>))"),
        ("vecmag_123", "F(llVecMag(<1.0,2.0,3.0>))"),
        ("vecmag_neg", "F(llVecMag(<-1.5,2.25,-3.125>))"),
        ("vecmag_fraction", "F(llVecMag(<0.1,0.2,0.3>))"),
        ("vecmag_rounding", "F(llVecMag(<9.12,8.96,-8.87>))"),
        ("vecmag_underflow", "F(llVecMag(<1.0e-20,0.0,0.0>))"),
        ("vecmag_overflow", "F(llVecMag(<3.0e38,3.0e38,0.0>))"),
        ("vecmag_big", "F(llVecMag(<1.0e19,1.0e19,1.0e19>))"),
        ("vecmag_nan", "F(llVecMag(<" + Nan + ",0.0,0.0>))"),
        ("vecmag_inf", "F(llVecMag(<" + Inf + ",1.0,0.0>))"),
        ("vecmag_neg_inf", "F(llVecMag(<0.0,0.0 - " + Inf + ",0.0>))"),
        ("vecnorm_zero", "V(llVecNorm(<0.0,0.0,0.0>))"),
        ("vecnorm_unit", "V(llVecNorm(<1.0,0.0,0.0>))"),
        ("vecnorm_123", "V(llVecNorm(<1.0,2.0,3.0>))"),
        ("vecnorm_neg", "V(llVecNorm(<-3.0,4.0,-12.0>))"),
        ("vecnorm_fraction", "V(llVecNorm(<0.1,0.2,0.3>))"),
        ("vecnorm_divide", "V(llVecNorm(<3.03,5.77,-8.12>))"),
        ("vecnorm_cutoff_below", "V(llVecNorm(<0.0009,0.0,0.0>))"),
        ("vecnorm_cutoff_at", "V(llVecNorm(<0.001,0.0,0.0>))"),
        ("vecnorm_cutoff_above", "V(llVecNorm(<0.0011,0.0,0.0>))"),
        ("vecnorm_small_spread", "V(llVecNorm(<0.0006,0.0006,0.0006>))"),
        ("vecnorm_nan", "V(llVecNorm(<" + Nan + ",1.0,0.0>))"),
        ("vecnorm_inf", "V(llVecNorm(<" + Inf + ",1.0,0.0>))"),
        ("vecnorm_overflow", "V(llVecNorm(<3.0e38,3.0e38,0.0>))"),
        ("vecnorm_neg_zero", "V(llVecNorm(<" + NegZero + ",2.0,0.0>))"),
        ("vecdist_same", "F(llVecDist(<1.0,2.0,3.0>,<1.0,2.0,3.0>))"),
        ("vecdist_345", "F(llVecDist(<0.0,0.0,0.0>,<3.0,4.0,0.0>))"),
        ("vecdist_123", "F(llVecDist(<1.0,2.0,3.0>,<4.0,6.0,8.0>))"),
        ("vecdist_fraction", "F(llVecDist(<0.1,0.2,0.3>,<-0.4,0.5,1.7>))"),
        ("vecdist_cancel", "F(llVecDist(<16777216.0,0.0,0.0>,<16777215.0,0.0,0.0>))"),
        ("vecdist_overflow", "F(llVecDist(<2.0e19,0.0,0.0>,<0.0,0.0,0.0>))"),
        ("vecdist_huge", "F(llVecDist(<3.0e38,0.0,0.0>,<-3.0e38,0.0,0.0>))"),
        ("vecdist_nan", "F(llVecDist(<" + Nan + ",0.0,0.0>,<0.0,0.0,0.0>))"),
        ("vecdist_inf", "F(llVecDist(<" + Inf + ",0.0,0.0>,<1.0,0.0,0.0>))"),
    };
}
