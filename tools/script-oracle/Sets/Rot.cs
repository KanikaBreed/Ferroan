// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// rot.txt: P4.F1.5's rotation cases (Q339, the ll half): one llSay line per
// case, the case name and the answer in the exact text of the vector script's
// own F and V functions. rot.lsl is the script and rot-cases.txt the name and
// expression of every line, from the same list. The Rust compare in
// crates/ferroan-scripting/tests/rot_angle.rs replays each case on the
// Ferroan engine and reads the same text back.

namespace Ferroan.ScriptOracle;

internal static partial class Program
{
    private sealed class RotSet : RecordingSet
    {
        public override string Name => "rot";

        public override string Record(string revision, bool yengine) =>
            RunSaidCases(revision, yengine, "rot", ExactScript(RotCases), RotCases.Length);

        public override IEnumerable<(string Name, string Text)> Inputs =>
            new[] { ("rot.lsl", ExactScript(RotCases)), ("rot-cases.txt", CasesText(RotCases)) };
    }

    // ── Rotation axis, angle and angle between (P4.F1.5) ─────────────────────

    // The P4.F1.5 cases (Q339, the ll half): llRot2Axis, llRot2Angle and
    // llAngleBetween (LSLSystemAPI.cs 1480-1516), Phlox's own double-precision
    // bodies taken from YEngine, not OpenMetaverse's GetAxisAngle. The cases
    // are the plan's (a tiny angle, a negative W, the zero quaternion, two zero
    // quaternions into llAngleBetween, a quotient that lands on 1) and the
    // edges of the formulas: the 1e-12 axis cut-off on either side, a -0 W
    // (not negative, so the axis keeps its sign), unnormalized and large-scale
    // inputs (the scale does not matter), a half turn, a quotient one rounding
    // under 1 and one a rounding above it (1.0000000000000002, which the
    // guard answers 0 and an unguarded acos answers NaN), an input whose
    // angle differs by an ulp when its squares are taken in float
    // (rot2angle_double_squares), and NaN and infinite components. Every input is a literal or
    // made at run time like the vector cases (TB253, the constant pool's one
    // zero sign); no case calls a function this row does not deliver, so the
    // Rust compare can replay each one.
    private const string Tiny = "<0.005,0.0,0.0,0.9999875>";
    private const string X90 = "<0.70710678,0.0,0.0,0.70710678>";
    private const string NegW = "<0.6,0.0,0.0,-0.8>";
    private const string Ident = "<0.0,0.0,0.0,1.0>";
    private const string ZeroRot = "<0.0,0.0,0.0,0.0>";

    private static readonly (string Name, string Expr)[] RotCases =
    {
        ("rot2axis_identity", "V(llRot2Axis(" + Ident + "))"),
        ("rot2axis_zero", "V(llRot2Axis(" + ZeroRot + "))"),
        ("rot2axis_x90", "V(llRot2Axis(" + X90 + "))"),
        ("rot2axis_neg_w", "V(llRot2Axis(" + NegW + "))"),
        ("rot2axis_tiny", "V(llRot2Axis(" + Tiny + "))"),
        ("rot2axis_unnormalized", "V(llRot2Axis(<1.0,2.0,3.0,4.0>))"),
        ("rot2axis_mixed", "V(llRot2Axis(<0.1,-0.2,0.3,-0.9>))"),
        ("rot2axis_below_cutoff", "V(llRot2Axis(<1.0e-13,0.0,0.0,1.0>))"),
        ("rot2axis_above_cutoff", "V(llRot2Axis(<2.0e-12,0.0,0.0,1.0>))"),
        ("rot2axis_neg_zero_w", "V(llRot2Axis(<0.6,0.0,0.0," + NegZero + ">))"),
        ("rot2axis_nan", "V(llRot2Axis(<" + Nan + ",0.0,0.0,1.0>))"),
        ("rot2axis_inf", "V(llRot2Axis(<" + Inf + ",0.0,0.0,1.0>))"),
        ("rot2axis_double_squares", "V(llRot2Axis(<0.2475,0.5494,0.2737,0.441>))"),
        ("rot2angle_identity", "F(llRot2Angle(" + Ident + "))"),
        ("rot2angle_zero", "F(llRot2Angle(" + ZeroRot + "))"),
        ("rot2angle_x90", "F(llRot2Angle(" + X90 + "))"),
        ("rot2angle_neg_w", "F(llRot2Angle(" + NegW + "))"),
        ("rot2angle_tiny", "F(llRot2Angle(" + Tiny + "))"),
        ("rot2angle_unnormalized", "F(llRot2Angle(<1.0,2.0,3.0,4.0>))"),
        ("rot2angle_mixed", "F(llRot2Angle(<0.1,-0.2,0.3,-0.9>))"),
        ("rot2angle_half_turn", "F(llRot2Angle(<1.0,0.0,0.0,0.0>))"),
        ("rot2angle_large", "F(llRot2Angle(<1000.0,0.0,0.0,1000.0>))"),
        ("rot2angle_nan", "F(llRot2Angle(<" + Nan + ",0.0,0.0,1.0>))"),
        ("rot2angle_inf", "F(llRot2Angle(<" + Inf + ",0.0,0.0,1.0>))"),
        ("rot2angle_double_squares", "F(llRot2Angle(<0.2475,0.5494,0.2737,0.441>))"),
        ("angle_same", "F(llAngleBetween(" + Ident + "," + Ident + "))"),
        ("angle_zero_both", "F(llAngleBetween(" + ZeroRot + "," + ZeroRot + "))"),
        ("angle_zero_one", "F(llAngleBetween(" + ZeroRot + "," + X90 + "))"),
        ("angle_x90", "F(llAngleBetween(" + Ident + "," + X90 + "))"),
        ("angle_opposite_sign", "F(llAngleBetween(" + Ident + ",<0.0,0.0,0.0,-1.0>))"),
        ("angle_half_turn", "F(llAngleBetween(" + Ident + ",<1.0,0.0,0.0,0.0>))"),
        ("angle_tiny", "F(llAngleBetween(" + Ident + "," + Tiny + "))"),
        ("angle_neg_w", "F(llAngleBetween(" + X90 + "," + NegW + "))"),
        ("angle_unnormalized", "F(llAngleBetween(<1.0,2.0,3.0,4.0>,<4.0,3.0,2.0,1.0>))"),
        ("angle_quotient_one", "F(llAngleBetween(<0.1,0.2,0.3,0.927>,<0.2,0.4,0.6,1.854>))"),
        ("angle_near_parallel", "F(llAngleBetween(<0.1,0.2,0.3,0.4>,<0.3,0.6,0.9,1.2>))"),
        ("angle_quotient_above_one", "F(llAngleBetween(<0.78,0.24,-0.14,-0.07>,<1.482,0.456,-0.266,-0.133>))"),
        ("angle_nan", "F(llAngleBetween(<" + Nan + ",0.0,0.0,1.0>," + Ident + "))"),
        ("angle_inf", "F(llAngleBetween(<" + Inf + ",0.0,0.0,1.0>," + Ident + "))"),
        ("angle_inf_zero", "F(llAngleBetween(<" + Inf + ",0.0,0.0,1.0>," + ZeroRot + "))"),
        ("angle_zero_inf", "F(llAngleBetween(" + ZeroRot + ",<" + Inf + ",0.0,0.0,1.0>))"),
    };
}
