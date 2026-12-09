// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// The script oracle (P4.19, extended by P4.F1.7, the F1.2 and F1.3 families,
// P4.F2.6, P4.F2.8, P4.19f, P4.19b and the P4.19n service-call lane). A real
// Phlox engine on a Tranquillity test scene, through the pin's
// Tests/InWorldz.Phlox.Tests/SchedulerHarness.cs, with DoWork pumped by hand.
// It records sixteen runs:
//
//   default.txt      Constants.DefaultScriptText rezzed in one prim: the events
//                    the script ran, what it said, the chat each viewer got from
//                    the pin's ChatModule, and the datagram the pin's
//                    LLClientView.SendChatMessage makes of each of those calls.
//   flood.txt        A script asleep in state_entry, then 70 posts (touch_start
//                    mixed with timer and on_rez): which posts were queued, which
//                    were dropped, and the queue the script is left with.
//   strings.txt      The fifteen string functions of P4.F1.7 (Q341) in one script
//                    with fixed asset and item ids: every say in order, the state
//                    the script is left in, and the DEBUG_CHANNEL shout the pin's
//                    PhloxExecutionScheduler.TerminateWithError makes when the
//                    last statement (an iwSubStringIndex past the end) throws.
//   overflow.txt     The llReplaceSubString count edges (Q341 review fix): the
//                    two counts beside i32::MIN, and the shout when the pin's
//                    checked Math.Abs throws OverflowException at it.
//   reset.txt        P4.19g's four runs on a hand-driven engine clock (Clock
//                    .SetSourceForTesting): a state change posts state_exit then
//                    state_entry and clears the queue and the listens, a timer is
//                    re-armed only when the new state has timer(), a reset does not
//                    keep globals, and the sixth reset in one clock second sleeps
//                    5 s. reset.lsl holds the four scripts, each after a
//                    "// == <name> ==" marker line. Every run's event list is the
//                    completed events in order; a timer handler is captured as it
//                    runs, inside the pass that woke it (EventTap's post hook).
//   permissions.txt  P4.19h's permission grants: llTakeControls called with the
//                    mask empty, denied with the pin's text on DEBUG_CHANNEL;
//                    then the owner answers the pin's llRequestPermissions
//                    question with the bit asked for and the call proceeds,
//                    leaving the Control record the take writes.
//   int.txt          P4.F1.2's conversion cases (Q336): one llSay line per case,
//                    the case name and the integer text of (string)(expr), for
//                    llFloor, llCeil, llRound and llModPow. int.lsl is the script
//                    and int-cases.txt the name and expression of every line,
//                    from the same list. The Rust compare replays each case on
//                    the Ferroan engine and reads the same text back.
//   int-kill.txt     P4.F1.2's kill case (Q336): a script that says "before",
//                    calls llModPow with modulus 0 and would say "after", run on
//                    the pin's engine with a fixed asset key. The recording holds
//                    the pin's TerminateWithError stop: the say it made before,
//                    the shout on DEBUG_CHANNEL carrying the asset key and the
//                    engine's message, the status the pin reads for the dead
//                    script, and that it is off the run queue. "after" is never
//                    said. int-kill.lsl is the script.
//   parsestring2list.txt
//                    The P4.F2.8 cases (Q362): one LSL script calling
//                    iwParseString2List once per case in state_entry, saying the
//                    entry count, and for each element its llGetListEntryType
//                    code and llList2String text. The `in` lines are the arguments
//                    the tool passed to the script; the `out` and `elem` lines
//                    are what the engine said. The run's culture is en-US, the
//                    culture the pin region runs these under (Culture.cs 84);
//                    the case list carries the capitalization and infinity cases
//                    that read it.
//   mindelay.txt     P4.19f's minimum event delay on a hand-driven engine
//                    clock: llMinEventDelay(0.5) sets a 500 ms floor, the
//                    script's own start arms it (the load posts the changed
//                    bits its state source brings - the region start's - and
//                    that handler's start is the first after the floor was
//                    set), and a touch and a scale or position changed
//                    arriving inside the window stay queued on the script's
//                    own queue instead of running or dropping, until the
//                    floor's wake delivers them in order. mindelay.lsl holds
//                    the script. The floor, the armed wake, the held queue
//                    and the changed masks are read from the engine's own
//                    state, not written from the recorder's constants.
//   service.txt      P4.19n's service-call lane, also on the frozen engine clock
//                    and the code-default deferral mode auto: one parked call
//                    held at a gate the run controls, a single delivery when the
//                    worker and the deadline both finish, FailureValue when the
//                    deadline wins and the late answer is dropped, and the async
//                    lane's cap of 6 in flight (MAX_ASYNC_WORKERS). service.lsl
//                    holds the scripts behind the same marker lines.
//   timers.txt       P4.19b's timer rules on a hand-driven engine clock: a
//                    below-floor llSetTimerEvent request becomes the floor, zero
//                    and negative stop the timer and are not raised, a timer that
//                    fired while the script slept waits as the one queued timer,
//                    a re-arm replaces it, and the next arm is the delivery of the
//                    event, not its fire. timers.lsl holds the script. The floor,
//                    the interval, the armed wake, the queued event and the timer
//                    handles are read from the engine's own state, not written
//                    from the recorder's constants.
//   vec.txt          P4.F1.3's vector cases (Q337, the ll half): llVecMag,
//                    llVecNorm and llVecDist, one llSay line per case, the case
//                    name and the answer in the exact text of the script's own
//                    F and V functions (sign, 24-bit significand, power of two).
//                    vec.lsl is the script and vec-cases.txt the name and
//                    expression of every line.
//   json.txt         P4.F2.6's JSON getter cases (Q360): one llSay line per case,
//                    in the order the script says them. The Rust compare in
//                    crates/ferroan-scripting/src/json.rs mirrors the same table.
//   json-lone-surrogate-get.txt
//                    P4.F2.6: llJsonGetValue of a string holding a lone \ud800
//                    escape. The script dies; the shout, the stopped state and the
//                    terminated reason are recorded.
//   json-lone-surrogate-list.txt
//                    P4.F2.6: the same string through llJson2List.
//
// The runs execute under the server's culture, en-US (Culture.cs 84), which
// llToUpper and llToLower read. digest.txt is SHA-256 of default.txt, flood.txt,
// strings.txt, overflow.txt, reset.txt, permissions.txt, int.txt, int-kill.txt,
// parsestring2list.txt, mindelay.txt, timers.txt, vec.txt, json.txt,
// json-lone-surrogate-get.txt, json-lone-surrogate-list.txt and service.txt
// joined, in that order.
// --yengine stands YEngine up first, as a region running both engines does; the
// files must not change.

using System.Collections;
using System.Globalization;
using System.Net;
using System.Net.Sockets;
using System.Reflection;
using System.Runtime.CompilerServices;
using System.Runtime.ExceptionServices;
using System.Security.Cryptography;
using System.Text;
using System.Threading;
using InWorldz.Phlox.Glue;
using InWorldz.Phlox.Tests;
using InWorldz.Phlox.Types;
using InWorldz.Phlox.VM;
using Nini.Config;
using OpenMetaverse;
using Phlox.ScriptEngine;
using OpenSim.Framework;
using OpenSim.Region.ClientStack.LindenUDP;
using OpenSim.Region.CoreModules.Avatar.Chat;
using OpenSim.Region.Framework.Scenes;
using OpenSim.Services.Interfaces;
using OpenSim.Tests.Common;
using TokenBucket = OpenSim.Region.ClientStack.LindenUDP.TokenBucket;

namespace Ferroan.ScriptOracle;

internal static class Program
{
    // The fields the Rust compare places its prim and viewers with.
    private static readonly UUID Source = new("00000000-0000-0000-0000-000000001111");
    private static readonly UUID Owner = new("00000000-0000-0000-0000-000000002222");
    private static readonly UUID NearId = new("00000000-0000-0000-0000-000000003333");
    private static readonly UUID FarId = new("00000000-0000-0000-0000-000000004444");
    // The script asset the kill run rez's with (Q336). The pin's
    // TerminateWithError shouts the script's asset key
    // (PhloxExecutionScheduler.cs 3475), so the kill run rez's with a fixed
    // asset id and the recording carries it; the item id stays the harness's.
    private static readonly UUID KillAsset = new("00000000-0000-0000-0000-000000005555");
    private const string PrimName = "Prim";
    private static readonly Vector3 PrimAt = new(12.5f, 40f, 23f);
    private static readonly Vector3 NearAt = new(12.5f, 50f, 23f);
    private static readonly Vector3 FarAt = new(100f, 200f, 23f);
    // Where the owner stands for the permission run: the granter of the grant.
    private static readonly Vector3 GranterAt = new(12.5f, 46f, 23f);

    // The culture the server runs under, the one Culture.cs sets.
    private static readonly CultureInfo ServerCulture = new("en-US", false);

    private const string FloodScript =
        "default\n{\n    state_entry()\n    {\n        llSleep(600.0);\n    }\n"
        + "    touch_start(integer n)\n    {\n    }\n"
        + "    timer()\n    {\n    }\n"
        + "    on_rez(integer p)\n    {\n    }\n}\n";

    // P4.19h: the same gated call twice. state_entry reads the empty mask, calls
    // llTakeControls (denied), and asks the owner for PERMISSION_TAKE_CONTROLS;
    // run_time_permissions calls llTakeControls again, with the bit set.
    private const string PermissionsScript =
        "default\n{\n    state_entry()\n    {\n"
        + "        llSay(0, \"mask \" + (string)llGetPermissions());\n"
        + "        llTakeControls(CONTROL_LBUTTON, TRUE, FALSE);\n"
        + "        llRequestPermissions(llGetOwner(), PERMISSION_TAKE_CONTROLS);\n"
        + "    }\n"
        + "    run_time_permissions(integer mask)\n    {\n"
        + "        llSay(0, \"grant \" + (string)mask);\n"
        + "        llTakeControls(CONTROL_LBUTTON, TRUE, FALSE);\n"
        + "    }\n}\n";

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

    // The kill case (Q336): the pin's llModPow reduces `a` modulo `c` as its
    // first statement (LSLSystemAPI.cs 1518-1527), so modulus 0 throws
    // DivideByZeroException for every exponent, and the script dies with the
    // shout the plan's section 1 records. The exponent here is 0 on purpose:
    // an implementation that answered a non-positive exponent before reducing
    // would return 1 and keep the script alive, and this recording would not
    // match. The modulus is read from a run-time value, not written as the
    // literal 0, so no compiler folding can answer the call before the engine
    // runs it; llGetTime() * 0.0 is 0.0 on both engines and the cast is 0.
    private const string KillScript =
        "default\n{\n    state_entry()\n    {\n"
        + "        llSay(0, \"before\");\n"
        + "        integer m = (integer)(llGetTime() * 0.0);\n"
        + "        llModPow(1, 0, m);\n"
        + "        llSay(0, \"after\");\n"
        + "    }\n}\n";

    // P4.19f: the minimum event delay script. state_entry sets the floor and
    // says the entry; the script's start also brings its arrival changed (the
    // bits the load's state source carries), and the arrival changed's handler
    // start is the first handler start after the floor was set - it arms the
    // floor. The touch, the scale change and the position change that follow
    // inside the window stay queued; the touch counter names the held touch's
    // run in the says.
    private const string MinDelayScript =
        "integer gTouches;\n"
        + "default\n"
        + "{\n"
        + "    state_entry()\n"
        + "    {\n"
        + "        llMinEventDelay(0.5);\n"
        + "        llSay(0, \"entry\");\n"
        + "    }\n"
        + "    touch_start(integer number)\n"
        + "    {\n"
        + "        gTouches = gTouches + 1;\n"
        + "        llSay(0, \"touch \" + (string)gTouches);\n"
        + "    }\n"
        + "    changed(integer mask)\n"
        + "    {\n"
        + "        llSay(0, \"changed \" + (string)mask);\n"
        + "    }\n"
        + "}\n";

    // P4.19b: the timer script. One listen drives every stage by chat on channel
    // 7; each command names the call it makes, so the requests stay literals in
    // the source and the script hash ties them to the recording. The busy
    // handlers sleep five engine seconds: a timer that fires inside the sleep
    // waits on the script's queue, and the re-arm handler calls
    // llSetTimerEvent after the sleep, before it returns, so the queued timer
    // meets a new request while it waits.
    private const string TimerScript =
        "default\n"
        + "{\n"
        + "    state_entry()\n"
        + "    {\n"
        + "        llListen(7, \"\", NULL_KEY, \"\");\n"
        + "        llSay(0, \"entry\");\n"
        + "    }\n"
        + "    timer()\n"
        + "    {\n"
        + "        llSay(0, \"tick\");\n"
        + "    }\n"
        + "    listen(integer c, string n, key k, string m)\n"
        + "    {\n"
        + "        if (m == \"t:ten\")\n"
        + "        {\n"
        + "            llSetTimerEvent(0.1);\n"
        + "            llSay(0, \"ten\");\n"
        + "        }\n"
        + "        else if (m == \"t:floor\")\n"
        + "        {\n"
        + "            llSetTimerEvent(0.01);\n"
        + "            llSay(0, \"floor\");\n"
        + "        }\n"
        + "        else if (m == \"t:half\")\n"
        + "        {\n"
        + "            llSetTimerEvent(0.5);\n"
        + "            llSay(0, \"half\");\n"
        + "        }\n"
        + "        else if (m == \"t:zero\")\n"
        + "        {\n"
        + "            llSetTimerEvent(0.0);\n"
        + "            llSay(0, \"zero\");\n"
        + "        }\n"
        + "        else if (m == \"t:neg\")\n"
        + "        {\n"
        + "            llSetTimerEvent(-1.0);\n"
        + "            llSay(0, \"neg\");\n"
        + "        }\n"
        + "        else if (m == \"t:busy\")\n"
        + "        {\n"
        + "            llSay(0, \"busy\");\n"
        + "            llSleep(5.0);\n"
        + "        }\n"
        + "        else if (m == \"t:busy-rearm\")\n"
        + "        {\n"
        + "            llSay(0, \"busy\");\n"
        + "            llSleep(5.0);\n"
        + "            llSetTimerEvent(0.5);\n"
        + "            llSay(0, \"rearmed\");\n"
        + "        }\n"
        + "    }\n"
        + "}\n";

    // ── Exact float text (P4.F1.3 onward) ─────────────────────────────────────

    // (string)(float) says six decimals, so an answer one ulp off the pin's
    // reads the same. The float rows' scripts say their answers through these
    // two functions instead: F writes a float as its sign, its 24-bit
    // significand and its power of two ("+10485760p-21" is 5.0), as +0 or -0,
    // as +inf or -inf, or as nan; V writes a vector as three of those. Every
    // step is exact on both engines: halving a value at or above 2 and
    // doubling one below 1 lose no bit, and the significand is an integer
    // below 2^24. The sign of a zero is read with llAtan2(0.0, f), which is pi
    // for -0 and 0 for +0, because a negative zero compares equal to zero.
    private const string ExactText =
        "string F(float f)\n{\n"
        + "    if (f != f) return \"nan\";\n"
        + "    string s = \"+\";\n"
        + "    if (f < 0.0)\n    {\n        s = \"-\";\n        f = -f;\n    }\n"
        + "    else if (f == 0.0)\n    {\n"
        + "        if (llAtan2(0.0, f) > 1.0) s = \"-\";\n"
        + "        return s + \"0\";\n    }\n"
        + "    if (f - f != 0.0) return s + \"inf\";\n"
        + "    integer e = 0;\n"
        + "    while (f >= 2.0)\n    {\n        f = f / 2.0;\n        e = e + 1;\n    }\n"
        + "    while (f < 1.0)\n    {\n        f = f * 2.0;\n        e = e - 1;\n    }\n"
        + "    return s + (string)((integer)(f * 8388608.0)) + \"p\" + (string)(e - 23);\n}\n\n"
        + "string V(vector v)\n{\n"
        + "    return \"<\" + F(v.x) + \",\" + F(v.y) + \",\" + F(v.z) + \">\";\n}\n\n";

    /// <summary>A said-case script: <see cref="ExactText"/>, then one llSay line per case, in list order.</summary>
    private static string ExactScript((string Name, string Expr)[] cases)
    {
        var sb = new StringBuilder(ExactText);
        sb.Append("default\n{\n    state_entry()\n    {\n");
        foreach (var (name, expr) in cases)
        {
            sb.Append("        llSay(0, \"").Append(name).Append(" \" + ").Append(expr).Append(");\n");
        }
        sb.Append("    }\n}\n");
        return sb.ToString();
    }

    /// <summary>The case name and expression of every said line, tab separated.</summary>
    private static string CasesText((string Name, string Expr)[] cases)
    {
        var sb = new StringBuilder();
        foreach (var (name, expr) in cases)
        {
            sb.Append(name).Append('\t').Append(expr).Append('\n');
        }
        return sb.ToString();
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

    // The flood: 70 posts while the script sleeps. 63 touch_start and one
    // timer fill the queue to 64. The next touch_start meets a queue of
    // exactly 64; then on_rez, touch_start and timer go on past it.
    private static readonly (SupportedEventList.Events Type, int Count)[] FloodPosts =
    {
        (SupportedEventList.Events.TOUCH_START, 30),
        (SupportedEventList.Events.TIMER, 1),
        (SupportedEventList.Events.TOUCH_START, 33),
        (SupportedEventList.Events.TOUCH_START, 1),
        (SupportedEventList.Events.ON_REZ, 1),
        (SupportedEventList.Events.TOUCH_START, 2),
        (SupportedEventList.Events.TIMER, 1),
        (SupportedEventList.Events.TOUCH_START, 1),
    };

    // P4.F1.7 (Q341): the fifteen string functions in one script. Non-ASCII
    // strings are built at run time with llChar, so the source stays ASCII.
    // Every result is one say on channel 7 as "label|value". The last
    // statement throws on purpose: Phlox kills the script there and shouts
    // the error on DEBUG_CHANNEL, and that shout is part of the recording.
    // The ids below pin the asset the kill shout names. The asset id is
    // unique across every run of one process: the harness's asset service
    // is shared, and two runs that pin the same id leave the later run's
    // load reading the earlier run's text — the strings run and Q336's
    // modulus-zero kill run once both pinned …5555, and the kill run
    // executed the strings script.
    private static readonly UUID StringsAsset = new("00000000-0000-0000-0000-000000005557");
    private static readonly UUID StringsItem = new("00000000-0000-0000-0000-000000006666");

    // The overflow edges (Q341 review fix): the ids the kill shout names.
    private static readonly UUID OverflowAsset = new("00000000-0000-0000-0000-000000009999");
    private static readonly UUID OverflowItem = new("00000000-0000-0000-0000-00000000aaaa");

    private const string StringsScript = """
        // Q341 (P4.F1.7): the fifteen string functions of the pure-function
        // plan, recorded on the pin. Non-ASCII strings are built at run time
        // with llChar, so this source stays ASCII. Every result is one say on
        // channel 7 as "label|value". The last statement throws on purpose.

        default {
            state_entry() {
                string emoji = llChar(128512);                     // U+1F600, one surrogate pair
                string accented = "aBc" + llChar(231) + llChar(233);

                llSay(7, "length.empty|" + (string)llStringLength(""));
                llSay(7, "length.ascii|" + (string)llStringLength("abcdef"));
                llSay(7, "length.pair|" + (string)llStringLength(emoji));

                // The recording runs under the server's en-US culture
                // (Culture.cs 84). The pin's casing is the simple 1:1
                // mapping: the sharp s stays, where Unicode's full casing
                // expands it to SS (docs/found/Q341.md).
                llSay(7, "upper.plain|" + llToUpper(accented));
                llSay(7, "lower.plain|" + llToLower(accented));
                llSay(7, "lower.upper|" + llToLower("STRASSE"));
                // The two code points the invariant culture left alone and
                // the region's en-US maps: the dotless i up to I, the
                // dotted I down to i.
                llSay(7, "upper.dotless|" + llToUpper(llChar(305)));
                llSay(7, "lower.dotted|" + llToLower(llChar(304)));
                llSay(7, "upper.sharp|" + llToUpper("stra" + llChar(223) + "e"));

                llSay(7, "getsub.mid|" + llGetSubString("abcdef", 1, 3));
                llSay(7, "getsub.neg|" + llGetSubString("abcdef", -2, -1));
                llSay(7, "getsub.inv|" + llGetSubString("abcdef", 3, 1));
                llSay(7, "getsub.past|" + llGetSubString("abcdef", 4, 9));
                llSay(7, "getsub.wrap|" + llGetSubString("abcdef", 2, 1));

                llSay(7, "del.mid|" + llDeleteSubString("abcdef", 1, 2));
                llSay(7, "del.neg|" + llDeleteSubString("abcdef", -1, -1));
                llSay(7, "del.inv|" + llDeleteSubString("abcdef", 3, 1));
                llSay(7, "del.all|" + llDeleteSubString("abcdef", 0, 100));

                llSay(7, "insert.mid|" + llInsertString("abc", 1, "XY"));
                llSay(7, "insert.neg|" + llInsertString("abc", -1, "Z"));
                llSay(7, "insert.past|" + llInsertString("abc", 10, "Z"));

                llSay(7, "trim.none|" + llStringTrim("  hi  ", 0));
                llSay(7, "trim.head|" + llStringTrim("  hi  ", 1));
                llSay(7, "trim.tail|" + llStringTrim("  hi  ", 2));
                llSay(7, "trim.both|" + llStringTrim("  hi  ", 3));
                llSay(7, "trim.tab|" + llStringTrim("\t x \n", 3));

                llSay(7, "index.mid|" + (string)llSubStringIndex("abcabc", "c"));
                llSay(7, "index.miss|" + (string)llSubStringIndex("abc", "z"));
                llSay(7, "index.empty|" + (string)llSubStringIndex("abc", ""));
                llSay(7, "index.nosrc|" + (string)llSubStringIndex("", "x"));

                llSay(7, "repl.zero|" + llReplaceSubString("aXbXcX", "X", "__", 0));
                llSay(7, "repl.one|" + llReplaceSubString("aXbXcX", "X", "__", 1));
                llSay(7, "repl.end|" + llReplaceSubString("aXbXcX", "X", "__", -1));
                llSay(7, "repl.miss|" + llReplaceSubString("abc", "z", "__", 1));

                llSay(7, "char.neg|" + llChar(-1));
                llSay(7, "char.ascii|" + llChar(65));
                llSay(7, "char.nul|" + llChar(0));
                llSay(7, "char.pair|" + llChar(128512));

                llSay(7, "ord.pair|" + (string)llOrd(emoji, 0));
                llSay(7, "ord.neg|" + (string)llOrd(emoji, -1));
                llSay(7, "ord.out|" + (string)llOrd(emoji, 7));

                llSay(7, "rev.pair|" + iwReverseString(emoji));
                llSay(7, "rev.plain|" + iwReverseString("abc"));

                llSay(7, "c2i.pair|" + (string)iwChar2Int(emoji, 0));
                llSay(7, "c2i.neg|" + (string)iwChar2Int(emoji, -1));
                llSay(7, "c2i.out|" + (string)iwChar2Int(emoji, 9));
                llSay(7, "c2i.empty|" + (string)iwChar2Int("", 0));
                // The chain the review names: a lone unit survives
                // iwInt2Char, and iwChar2Int reads it back (15799, 15804).
                llSay(7, "c2i.surro|" + (string)iwChar2Int(iwInt2Char(55296), 0));

                llSay(7, "i2c.neg|" + iwInt2Char(-1));
                llSay(7, "i2c.big|" + iwInt2Char(65536));
                llSay(7, "i2c.surro|" + iwInt2Char(55296));
                llSay(7, "i2c.cjk|" + iwInt2Char(19968));

                llSay(7, "ssi.cs|" + (string)iwSubStringIndex("aBc", "B", 0, 1));
                llSay(7, "ssi.ci|" + (string)iwSubStringIndex("aBc", "b", 0, 0));
                llSay(7, "ssi.cimiss|" + (string)iwSubStringIndex("aBc", "b", 0, 1));
                // The zero flag selects ordinal-ignore-case (15632): É
                // holds é, and U+017F (long s) holds nothing but itself.
                llSay(7, "ssi.fold|" + (string)iwSubStringIndex(llChar(201) + "tage", llChar(233), 0, 0));
                llSay(7, "ssi.long1|" + (string)iwSubStringIndex("a" + llChar(383) + "b", "aSb", 0, 0));
                llSay(7, "ssi.long2|" + (string)iwSubStringIndex("aSb", "a" + llChar(383) + "b", 0, 0));
                llSay(7, "ssi.off|" + (string)iwSubStringIndex("abc", "c", 2, 0));
                llSay(7, "ssi.negoff|" + (string)iwSubStringIndex("abc", "b", -5, 0));
                llSay(7, "ssi.empty|" + (string)iwSubStringIndex("abc", "", 0, 0));
                // The second-pass review's fold: OrdinalIgnoreCase folds
                // supplementary pairs as the one code point they are —
                // Deseret U+10400 holds U+10428 at 0 and at 1 after a
                // unit, Adlam U+1E900 holds U+1E922, a different letter of
                // the script does not, and the unassigned region .NET's
                // comparison leaves folds with nothing but itself (probed
                // on .NET 10.0.14, docs/found/Q341.md). llChar builds the
                // characters: ConvertFromUtf32 carries supplementary
                // scalars, so this source stays ASCII.
                llSay(7, "ssi.deseret|" + (string)iwSubStringIndex(llChar(66560), llChar(66600), 0, 0));
                llSay(7, "ssi.deseret.off|" + (string)iwSubStringIndex("a" + llChar(66560), llChar(66600), 0, 0));
                llSay(7, "ssi.deseret.miss|" + (string)iwSubStringIndex(llChar(66560), llChar(66601), 0, 0));
                llSay(7, "ssi.adlam|" + (string)iwSubStringIndex(llChar(125184), llChar(125218), 0, 0));
                llSay(7, "ssi.unassigned|" + (string)iwSubStringIndex(llChar(93883), llChar(93856), 0, 0));

                llSay(7, "done|before-throw");
                // The kill: the offset is past the end. Phlox throws here,
                // the script dies, and the error is shouted on
                // DEBUG_CHANNEL. Nothing says after this line.
                iwSubStringIndex("abc", "z", 99, 0);
            }
        }
        """;

    // Q341 (review fix): llReplaceSubString at the count edges. The pin's
    // Math.Abs is checked: a count of i32::MIN throws OverflowException
    // after the empty-input checks and before the search, even when the
    // nonempty pattern has no match (LSLSystemAPI.cs 15689). LSL cannot
    // write the literal -2147483648, so the expression wraps to it. The
    // last statement throws on purpose, and the shout is part of the
    // recording.
    private const string OverflowScript = """
        // Q341 (review fix): llReplaceSubString at the count edges, recorded
        // on the pin. Every result is one say on channel 7 as
        // "label|value". The last statement throws on purpose.

        default {
            state_entry() {
                // Both counts are past the two matches, so each result
                // replaces every match: the negative from the end.
                llSay(7, "repl.min1|" + llReplaceSubString("aba", "a", "x", -2147483647));
                llSay(7, "repl.max|" + llReplaceSubString("aba", "a", "x", 2147483647));

                llSay(7, "done|before-throw");
                // The kill: the count is i32::MIN. The pin's Math.Abs throws
                // before the search, so the pattern missing changes nothing.
                // Phlox kills the script there and shouts the error on
                // DEBUG_CHANNEL. Nothing says after this line.
                llReplaceSubString("abc", "z", "x", -2147483647 - 1);
            }
        }
        """;

    // ── Reset and state change (P4.19g) ───────────────────────────────────────

    // The four scripts the reset run drives, in order. Each is compiled on its own;
    // reset.lsl holds them one after another behind a "// == <name> ==" marker line.
    private static readonly (string Name, string Source)[] ResetScripts =
    {
        ("state-change",
            "default {\n"
            + "    state_entry() {\n"
            + "        llListen(7, \"\", NULL_KEY, \"\");\n"
            + "        llSay(0, \"entry\");\n"
            + "        llSleep(30.0);\n"
            + "    }\n"
            + "    touch_start(integer n) {\n"
            + "        llSay(0, \"touched\");\n"
            + "        state quiet;\n"
            + "    }\n"
            + "    state_exit() {\n"
            + "        llSay(0, \"exit\");\n"
            + "    }\n"
            + "}\n"
            + "state quiet {\n"
            + "    state_entry() {\n"
            + "        llSay(0, \"quiet\");\n"
            + "    }\n"
            + "}\n"),
        ("timer",
            "default {\n"
            + "    state_entry() {\n"
            + "        llListen(7, \"\", NULL_KEY, \"\");\n"
            + "        llSetTimerEvent(0.2);\n"
            + "        llSay(0, \"entry\");\n"
            + "    }\n"
            + "    timer() {\n"
            + "        llSay(0, \"tick\");\n"
            + "    }\n"
            + "    listen(integer c, string n, key k, string m) {\n"
            + "        if (m == \"d:keep\") state withtimer;\n"
            + "        else if (m == \"d:drop\") state notimer;\n"
            + "    }\n"
            + "}\n"
            + "state withtimer {\n"
            + "    state_entry() {\n"
            + "        llListen(7, \"\", NULL_KEY, \"\");\n"
            + "        llSay(0, \"withtimer\");\n"
            + "    }\n"
            + "    timer() {\n"
            + "        llSay(0, \"tick\");\n"
            + "    }\n"
            + "    listen(integer c, string n, key k, string m) {\n"
            + "        if (m == \"d:drop\") state notimer;\n"
            + "    }\n"
            + "}\n"
            + "state notimer {\n"
            + "    state_entry() {\n"
            + "        llSay(0, \"notimer\");\n"
            + "    }\n"
            + "}\n"),
        ("globals-reset",
            "integer gCount;\n"
            + "default {\n"
            + "    state_entry() {\n"
            + "        llSay(0, \"entry g \" + (string)gCount);\n"
            + "        llListen(7, \"\", NULL_KEY, \"\");\n"
            + "    }\n"
            + "    listen(integer c, string n, key k, string m) {\n"
            + "        if (m == \"d:set\") {\n"
            + "            gCount = 42;\n"
            + "            llSay(0, \"set 42\");\n"
            + "        } else if (m == \"d:go\") {\n"
            + "            llSay(0, \"busy\");\n"
            + "            llSleep(1.0);\n"
            + "            llResetScript();\n"
            + "        }\n"
            + "    }\n"
            + "    touch_start(integer n) {\n"
            + "        llSay(0, \"touched\");\n"
            + "    }\n"
            + "}\n"),
        ("reset-storm",
            "default {\n"
            + "    state_entry() {\n"
            + "        llSay(0, \"entry\");\n"
            + "        llListen(7, \"\", NULL_KEY, \"\");\n"
            + "    }\n"
            + "    listen(integer c, string n, key k, string m) {\n"
            + "        if (m == \"d:reset\") llResetScript();\n"
            + "    }\n"
            + "}\n"),
    };

    private static readonly TimeSpan Cap = TimeSpan.FromSeconds(120);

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

    // The lone-surrogate scripts (P4.F2.6): a JSON string holding a lone
    // \ud800 escape. Phlox's GetString() is not caught (LSLSystemAPI.cs
    // 17777, 18238), so the script stops. Each says one marker line first, so
    // the recording shows the script ran and died in the JSON call.
    private static readonly string SurrogateGetScript = """
        // P4.F2.6 (Q360): llJsonGetValue of a lone \ud800 escape stops the script.
        default
        {
            state_entry()
            {
                llSay(0, "before");
                string v = llJsonGetValue("\"\\ud800\"", []);
            }
        }
        """;

    private static readonly string SurrogateListScript = """
        // P4.F2.6 (Q360): llJson2List of a lone \ud800 escape stops the script.
        default
        {
            state_entry()
            {
                llSay(0, "before");
                list v = llJson2List("[\"\\ud800\"]");
            }
        }
        """;

    // The death runs rez with both ids pinned, so the shout's asset id is fixed.
    private static readonly UUID SurrogateGetAsset = new("00000000-0000-0000-0000-000000005151");
    private static readonly UUID SurrogateGetItem = new("00000000-0000-0000-0000-000000005152");
    private static readonly UUID SurrogateListAsset = new("00000000-0000-0000-0000-000000005251");
    private static readonly UUID SurrogateListItem = new("00000000-0000-0000-0000-000000005252");

    // SlConst.cs 77: the error channel ShoutError speaks on.
    private const int DebugChannel = 2147483647;

    private static int Main(string[] args)
    {
        bool yengine = args.Contains("--yengine");
        string[] rest = args.Where(a => a != "--yengine").ToArray();
        if (rest.Length != 4 || (rest[0] != "generate" && rest[0] != "verify") || rest[2] != "--revision")
        {
            Console.Error.WriteLine("usage: ScriptOracle generate|verify <directory> --revision <sha> [--yengine]");
            return 2;
        }
        string action = rest[0];
        string directory = Path.GetFullPath(rest[1]);
        string revision = rest[3];
        // The server's culture: Culture.cs 84 and 99-107 set
        // CultureInfo("en-US", false) on the thread and as
        // DefaultThreadCurrentCulture, and llToUpper and llToLower read it
        // (LSLSystemAPI.cs 15569-15570, no Invariant). The plan's row says
        // the harness culture is en-US (PHASE4-FUNCTIONS-PURE.md, question 5).
        CultureInfo.DefaultThreadCurrentCulture = ServerCulture;
        CultureInfo.CurrentCulture = ServerCulture;
        // SceneHelpers loads the simulator service assemblies relative to the working directory.
        Directory.SetCurrentDirectory(AppContext.BaseDirectory);

        string defaults;
        string flood;
        string strings;
        string overflow;
        string reset;
        string permissions;
        string intValues;
        string intKill;
        string parseString2List;
        string minDelay;
        string timers;
        string vecValues;
        string json;
        string jsonGetDies;
        string jsonListDies;
        string service;
        try
        {
            defaults = RunDefault(revision, yengine);
            flood = RunFlood(revision, yengine);
            strings = RunStrings(revision, yengine);
            overflow = RunOverflow(revision, yengine);
            reset = RunReset(revision, yengine);
            permissions = RunPermissions(revision, yengine);
            intValues = RunIntValues(revision, yengine);
            intKill = RunIntKill(revision, yengine);
            parseString2List = RunParseString2List(revision, yengine);
            minDelay = RunMinDelay(revision, yengine);
            timers = RunTimers(revision, yengine);
            vecValues = RunSaidCases(revision, yengine, "vec", ExactScript(VecCases), VecCases.Length);
            json = RunJson(revision, yengine);
            jsonGetDies = RunJsonDies(revision, yengine, SurrogateGetScript, SurrogateGetAsset, SurrogateGetItem);
            jsonListDies = RunJsonDies(revision, yengine, SurrogateListScript, SurrogateListAsset, SurrogateListItem);
            service = RunServiceCall(revision, yengine);
        }
        catch (Exception e)
        {
            Console.Error.WriteLine("script oracle: " + e);
            return 1;
        }

        var utf8 = new UTF8Encoding(encoderShouldEmitUTF8Identifier: false);
        byte[] defaultBytes = utf8.GetBytes(defaults);
        byte[] floodBytes = utf8.GetBytes(flood);
        byte[] stringBytes = utf8.GetBytes(strings);
        byte[] overflowBytes = utf8.GetBytes(overflow);
        byte[] resetBytes = utf8.GetBytes(reset);
        byte[] permissionsBytes = utf8.GetBytes(permissions);
        byte[] intValuesBytes = utf8.GetBytes(intValues);
        byte[] intKillBytes = utf8.GetBytes(intKill);
        byte[] parseBytes = utf8.GetBytes(parseString2List);
        byte[] minDelayBytes = utf8.GetBytes(minDelay);
        byte[] timersBytes = utf8.GetBytes(timers);
        byte[] vecValuesBytes = utf8.GetBytes(vecValues);
        byte[] jsonBytes = utf8.GetBytes(json);
        byte[] jsonGetBytes = utf8.GetBytes(jsonGetDies);
        byte[] jsonListBytes = utf8.GetBytes(jsonListDies);
        byte[] serviceBytes = utf8.GetBytes(service);
        string digest = Hex(
            SHA256.HashData(
                defaultBytes.Concat(floodBytes).Concat(stringBytes).Concat(overflowBytes).Concat(resetBytes).Concat(permissionsBytes).Concat(intValuesBytes).Concat(intKillBytes).Concat(parseBytes).Concat(minDelayBytes).Concat(timersBytes).Concat(vecValuesBytes).Concat(jsonBytes).Concat(jsonGetBytes).Concat(jsonListBytes).Concat(serviceBytes).ToArray()))
            + "\n";
        var files = new (string Name, byte[] Bytes)[]
        {
            ("default.txt", defaultBytes),
            ("flood.txt", floodBytes),
            ("flood.lsl", utf8.GetBytes(FloodScript)),
            ("strings.txt", stringBytes),
            ("strings.lsl", utf8.GetBytes(StringsScript)),
            ("overflow.txt", overflowBytes),
            ("overflow.lsl", utf8.GetBytes(OverflowScript)),
            ("reset.txt", resetBytes),
            ("reset.lsl", utf8.GetBytes(ResetLsl())),
            ("permissions.txt", permissionsBytes),
            ("permissions.lsl", utf8.GetBytes(PermissionsScript)),
            ("int.txt", intValuesBytes),
            ("int.lsl", utf8.GetBytes(IntScript())),
            ("int-cases.txt", utf8.GetBytes(IntCasesText())),
            ("int-kill.txt", intKillBytes),
            ("int-kill.lsl", utf8.GetBytes(KillScript)),
            ("parsestring2list.txt", parseBytes),
            ("mindelay.txt", minDelayBytes),
            ("mindelay.lsl", utf8.GetBytes(MinDelayScript)),
            ("timers.txt", timersBytes),
            ("timers.lsl", utf8.GetBytes(TimerScript)),
            ("vec.txt", vecValuesBytes),
            ("vec.lsl", utf8.GetBytes(ExactScript(VecCases))),
            ("vec-cases.txt", utf8.GetBytes(CasesText(VecCases))),
            ("json.txt", jsonBytes),
            ("json.lsl", utf8.GetBytes(JsonScript)),
            ("json-lone-surrogate-get.txt", jsonGetBytes),
            ("json-lone-surrogate-get.lsl", utf8.GetBytes(SurrogateGetScript)),
            ("json-lone-surrogate-list.txt", jsonListBytes),
            ("json-lone-surrogate-list.lsl", utf8.GetBytes(SurrogateListScript)),
            ("service.txt", serviceBytes),
            ("service.lsl", utf8.GetBytes(ServiceLsl())),
            ("digest.txt", utf8.GetBytes(digest)),
        };

        if (action == "generate")
        {
            Directory.CreateDirectory(directory);
            foreach (var (name, bytes) in files) File.WriteAllBytes(Path.Combine(directory, name), bytes);
            Console.WriteLine($"script oracle: wrote {directory} ({digest.Trim()})");
            return 0;
        }
        int failures = 0;
        foreach (var (name, bytes) in files)
        {
            string path = Path.Combine(directory, name);
            if (!SameBytes(path, bytes))
            {
                Console.Error.WriteLine($"script oracle: {name} differs from this run");
                failures++;
            }
        }
        if (failures != 0) return 1;
        Console.WriteLine($"script oracle: {directory} matches ({digest.Trim()})");
        return 0;
    }

    /// <summary>
    /// Whether the file at <paramref name="path"/> holds exactly <paramref name="want"/>. It reads at most one byte
    /// more than <paramref name="want"/>, so an oversized file is a mismatch and is never read whole.
    /// </summary>
    private static bool SameBytes(string path, byte[] want)
    {
        try
        {
            using var file = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read);
            byte[] got = new byte[want.Length + 1];
            int filled = 0;
            while (filled < got.Length)
            {
                int n = file.Read(got, filled, got.Length - filled);
                if (n == 0) break;
                filled += n;
            }
            return filled == want.Length && got.AsSpan(0, filled).SequenceEqual(want);
        }
        catch (IOException)
        {
            return false;
        }
        catch (UnauthorizedAccessException)
        {
            return false;
        }
    }

    // ── The default script ────────────────────────────────────────────────────

    private static string RunDefault(string revision, bool yengine)
    {
        using var h = new SchedulerHarness(cfg => cfg.AddConfig("Chat"), withYEngine: yengine);
        RequireEngines(h, yengine);
        SceneHelpers.SetupSceneModules(h.Scene, h.Config, new ChatModule());

        var part = new SceneObjectPart(Owner, PrimitiveBaseShape.Default, Vector3.Zero, Quaternion.Identity, Vector3.Zero)
        {
            Name = PrimName,
            UUID = Source,
            Scale = Vector3.One,
        };
        var group = new SceneObjectGroup(part);
        h.Scene.AddNewSceneObject(group, false);
        group.AbsolutePosition = PrimAt;

        var near = Viewer(h, NearId, NearAt);
        var far = Viewer(h, FarId, FarAt);
        var nearChat = new List<ChatCall>();
        var farChat = new List<ChatCall>();
        near.OnReceivedChatMessage += (m, t, p, n, f, o, s, a) => { lock (nearChat) nearChat.Add(new ChatCall(m, t, p, n, f, o, s, a)); };
        far.OnReceivedChatMessage += (m, t, p, n, f, o, s, a) => { lock (farChat) farChat.Add(new ChatCall(m, t, p, n, f, o, s, a)); };

        string source = Constants.DefaultScriptText;
        UUID item = h.RezScriptInto(part, source);
        var tap = new EventTap(h, item);
        if (!tap.PumpUntil(() => tap.Finished(SupportedEventList.Events.STATE_ENTRY) && h.Said.Count > 0, Cap))
            throw new InvalidOperationException("the default script did not finish state_entry: " + h.Diagnose(item));
        // A fixed window after it, so an event or a line that comes later is recorded too.
        tap.PumpFor(TimeSpan.FromMilliseconds(500));
        if (h.RunStateOf(item) != "Waiting")
            throw new InvalidOperationException("the default script is " + h.RunStateOf(item));

        var sb = new StringBuilder();
        Line(sb, "pin " + revision);
        Line(sb, "engine " + h.Engine.Name);
        Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(source))));
        Line(sb, "prim " + PrimName + " " + Source + " owner " + Owner + " at " + V(PrimAt));
        Line(sb, "viewer near " + NearId + " at " + V(NearAt));
        Line(sb, "viewer far " + FarId + " at " + V(FarAt));
        foreach (string e in tap.Log) Line(sb, "event " + e);
        foreach (var (channel, message) in h.SaidOn) Line(sb, "said " + channel + " " + Hex(Encoding.UTF8.GetBytes(message)));
        ChatCall[] nearCalls;
        ChatCall[] farCalls;
        lock (nearChat) nearCalls = nearChat.ToArray();
        lock (farChat) farCalls = farChat.ToArray();
        foreach (ChatCall c in nearCalls) Line(sb, "chat near " + c.Fields());
        foreach (ChatCall c in farCalls) Line(sb, "chat far " + c.Fields());
        // TestClient takes SendChatMessage's arguments before any bytes are made. Each call is handed to the pin's
        // own LLClientView.SendChatMessage on a fresh circuit, and the datagram it puts on the socket is recorded.
        foreach (ChatCall c in nearCalls) Line(sb, "packet near " + Hex(c.Datagram()));
        foreach (ChatCall c in farCalls) Line(sb, "packet far " + Hex(c.Datagram()));
        Line(sb, "queue " + tap.Queue().Count);
        return sb.ToString();
    }

    private static TestClient Viewer(SchedulerHarness h, UUID id, Vector3 at)
    {
        var sp = SceneHelpers.AddScenePresence(h.Scene, id);
        sp.AbsolutePosition = at;
        if (Vector3.Distance(sp.AbsolutePosition, at) > 0.01f)
            throw new InvalidOperationException("viewer " + id + " is at " + sp.AbsolutePosition + ", not " + at);
        return (TestClient)sp.ControllingClient;
    }

    /// <summary>One SendChatMessage call a viewer's TestClient received, with the arguments as passed.</summary>
    private sealed record ChatCall(
        string Message, byte Type, Vector3 From, string Name, UUID Source, UUID Owner, byte SourceType, byte Audible)
    {
        public string Fields()
            => "type " + Type + " source " + SourceType + " audible " + Audible
               + " from " + Source + " owner " + Owner + " at " + V(From)
               + " name " + Hex(Encoding.UTF8.GetBytes(Name ?? string.Empty))
               + " message " + Hex(Encoding.UTF8.GetBytes(Message ?? string.Empty));

        /// <summary>
        /// The datagram the pin's LLClientView.SendChatMessage sends for this call: the first reliable packet of a
        /// fresh LLUDPClient, sent through LLUDPServer to a loopback socket and read back from it.
        /// </summary>
        public byte[] Datagram()
        {
            using var listener = new UdpClient(new IPEndPoint(IPAddress.Loopback, 0));
            var remote = (IPEndPoint)listener.Client.LocalEndPoint!;
            using var serverSocket = new Socket(AddressFamily.InterNetwork, SocketType.Dgram, ProtocolType.Udp);
            serverSocket.Bind(new IPEndPoint(IPAddress.Loopback, 0));
            var server = (LLUDPServer)RuntimeHelpers.GetUninitializedObject(typeof(LLUDPServer));
            SetMember(server, "m_udpSocket", serverSocket);
            var rates = new ThrottleRates(new IniConfigSource(new StringReader("")));
            var parent = new TokenBucket(null, rates.Total, rates.Total);
            var client = new LLUDPClient(server, rates, parent, 1, UUID.Zero, remote, 0, 0);
            if (!client.IsConnected)
                throw new InvalidOperationException("the capture circuit is not connected");
            var view = (LLClientView)RuntimeHelpers.GetUninitializedObject(typeof(LLClientView));
            SetMember(view, "m_udpServer", server);
            SetMember(view, "m_udpClient", client);
            view.SendChatMessage(Message, Type, From, Name, Source, Owner, SourceType, Audible);
            listener.Client.ReceiveTimeout = 2000;
            IPEndPoint from = new(IPAddress.Any, 0);
            byte[] got = listener.Receive(ref from);
            if (got.Length < 10 || got[0] != 0x40 || got[1] != 0 || got[2] != 0 || got[3] != 0 || got[4] != 1
                || got[6] != 0xff || got[7] != 0xff || got[8] != 0 || got[9] != 139)
                throw new InvalidOperationException(
                    "the chat datagram is not the first reliable ChatFromSimulator "
                    + Convert.ToHexString(got.AsSpan(0, Math.Min(10, got.Length))));
            if (client.CurrentSequence != 1)
                throw new InvalidOperationException("the capture circuit is at sequence " + client.CurrentSequence);
            listener.Client.ReceiveTimeout = 200;
            try
            {
                listener.Receive(ref from);
                throw new InvalidOperationException("SendChatMessage sent more than one datagram");
            }
            catch (SocketException e) when (e.SocketErrorCode == SocketError.TimedOut)
            {
            }
            return got;
        }
    }

    private static void SetMember(object target, string name, object value)
    {
        for (Type cursor = target.GetType(); cursor != null; cursor = cursor.BaseType)
        {
            FieldInfo field = cursor.GetField(name, BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic);
            if (field != null)
            {
                field.SetValue(target, value);
                return;
            }
        }
        throw new InvalidOperationException(name + " was not found");
    }

    // ── The flood ─────────────────────────────────────────────────────────────

    private static string RunFlood(string revision, bool yengine)
    {
        using var h = new SchedulerHarness(withYEngine: yengine);
        RequireEngines(h, yengine);
        UUID item = h.RezScript(FloodScript);
        var tap = new EventTap(h, item);
        if (!tap.PumpUntil(() => h.RunStateOf(item) == "Sleeping", Cap))
            throw new InvalidOperationException("the flood script did not reach llSleep: " + h.Diagnose(item));
        if (tap.Queue().Count != 0)
            throw new InvalidOperationException("the flood script's queue is not empty before the flood");

        var exe = h.Engine.GetType().GetField("m_ExeScheduler", BindingFlags.NonPublic | BindingFlags.Instance)!.GetValue(h.Engine)!;
        var post = exe.GetType().GetMethod("PostEvent")!;
        var posts = new List<(SupportedEventList.Events Type, PostedEvent Evt, Ref<bool> Completed)>();
        foreach (var (type, count) in FloodPosts)
        {
            for (int i = 0; i < count; i++)
            {
                var done = new Ref<bool>();
                var evt = new PostedEvent
                {
                    EventType = type,
                    Args = type switch
                    {
                        SupportedEventList.Events.TOUCH_START => new object[] { 1 },
                        SupportedEventList.Events.ON_REZ => new object[] { 0 },
                        _ => Array.Empty<object>(),
                    },
                    Completed = () => done.Value = true,
                };
                posts.Add((type, evt, done));
                post.Invoke(exe, new object[] { item, evt });
            }
        }
        // One pass of the execution scheduler takes the posts in; the script sleeps through it.
        tap.ExePass();
        if (h.RunStateOf(item) != "Sleeping")
            throw new InvalidOperationException("the flood script woke: " + h.RunStateOf(item));
        var exePending = exe.GetType().GetProperty("PendingEventCount", BindingFlags.NonPublic | BindingFlags.Instance)!;
        if ((int)exePending.GetValue(exe)! != 0)
            throw new InvalidOperationException("posts are still pending after the pass");

        List<PostedEvent> queue = tap.Queue();
        var sb = new StringBuilder();
        Line(sb, "pin " + revision);
        Line(sb, "engine " + h.Engine.Name);
        Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(FloodScript))));
        Line(sb, "busy " + h.RunStateOf(item));
        int dropped = 0;
        for (int i = 0; i < posts.Count; i++)
        {
            var (type, evt, completed) = posts[i];
            bool queued = queue.Any(q => ReferenceEquals(q, evt));
            if (queued == completed.Value)
                throw new InvalidOperationException($"post {i + 1} is {(queued ? "queued and completed" : "neither queued nor completed")}");
            if (!queued) dropped++;
            Line(sb, $"post {i + 1} {type} {(queued ? "queued" : "dropped")}");
        }
        Line(sb, "posted " + posts.Count);
        Line(sb, "dropped " + dropped);
        Line(sb, "queued " + queue.Count);
        foreach (var evt in queue)
        {
            int index = posts.FindIndex(p => ReferenceEquals(p.Evt, evt));
            if (index < 0) throw new InvalidOperationException("the queue holds an event the flood did not post: " + evt.EventType);
            Line(sb, $"queue {index + 1} {evt.EventType}");
        }
        return sb.ToString();
    }

    // ── The strings (P4.F1.7, Q341) ───────────────────────────────────────────

    private static string RunStrings(string revision, bool yengine)
    {
        using var h = new SchedulerHarness(cfg => cfg.AddConfig("Chat"), withYEngine: yengine);
        RequireEngines(h, yengine);
        SceneHelpers.SetupSceneModules(h.Scene, h.Config, new ChatModule());

        string source = StringsScript;
        UUID item = h.RezScript(source, StringsAsset, StringsItem);
        var tap = new EventTap(h, item);
        // The script ends in a throw: PhloxExecutionScheduler.TerminateWithError
        // sets RunState to Killed and shouts the error on DEBUG_CHANNEL. Either
        // signal ends the pump; the shout is the one that carries the pin's
        // exact wording, so it is recorded like every other say.
        if (!tap.PumpUntil(
                () => h.SaidOn.Any(s => s.Message.StartsWith("Script error:")) || h.RunStateOf(item) == "Killed",
                Cap))
        {
            throw new InvalidOperationException("the strings script did not reach its throw: " + h.Diagnose(item));
        }
        // A fixed window after the kill, so a line that comes late is recorded too.
        tap.PumpFor(TimeSpan.FromMilliseconds(200));

        var sb = new StringBuilder();
        Line(sb, "pin " + revision);
        Line(sb, "engine " + h.Engine.Name);
        Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(source))));
        Line(sb, "asset " + StringsAsset + " item " + StringsItem);
        foreach (var (channel, message) in h.SaidOn)
            Line(sb, "said " + channel + " " + Hex(Encoding.UTF8.GetBytes(message)));
        Line(sb, "state " + h.RunStateOf(item));
        Line(sb, "queue " + (h.InterpreterFor(item) == null
            ? "(no interpreter)"
            : tap.Queue().Count.ToString(CultureInfo.InvariantCulture)));
        return sb.ToString();
    }

    // ── The overflow (Q341 review fix) ────────────────────────────────────────

    private static string RunOverflow(string revision, bool yengine)
    {
        using var h = new SchedulerHarness(cfg => cfg.AddConfig("Chat"), withYEngine: yengine);
        RequireEngines(h, yengine);
        SceneHelpers.SetupSceneModules(h.Scene, h.Config, new ChatModule());

        string source = OverflowScript;
        UUID item = h.RezScript(source, OverflowAsset, OverflowItem);
        var tap = new EventTap(h, item);
        // The script ends in a throw: PhloxExecutionScheduler.TerminateWithError
        // sets RunState to Killed and shouts the OverflowException on
        // DEBUG_CHANNEL. Either signal ends the pump; the shout is recorded
        // like every other say.
        if (!tap.PumpUntil(
                () => h.SaidOn.Any(s => s.Message.StartsWith("Script error:")) || h.RunStateOf(item) == "Killed",
                Cap))
        {
            throw new InvalidOperationException("the overflow script did not reach its throw: " + h.Diagnose(item));
        }
        // A fixed window after the kill, so a line that comes late is recorded too.
        tap.PumpFor(TimeSpan.FromMilliseconds(200));

        var sb = new StringBuilder();
        Line(sb, "pin " + revision);
        Line(sb, "engine " + h.Engine.Name);
        Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(source))));
        Line(sb, "asset " + OverflowAsset + " item " + OverflowItem);
        foreach (var (channel, message) in h.SaidOn)
            Line(sb, "said " + channel + " " + Hex(Encoding.UTF8.GetBytes(message)));
        Line(sb, "state " + h.RunStateOf(item));
        Line(sb, "queue " + (h.InterpreterFor(item) == null
            ? "(no interpreter)"
            : tap.Queue().Count.ToString(CultureInfo.InvariantCulture)));
        return sb.ToString();
    }

    // ── Reset and state change (P4.19g) ───────────────────────────────────────

    /// <summary>One section of the reset run: the engine it ran on and its recorded lines.</summary>
    private sealed record Section(string Engine, string Body);

    /// <summary>
    /// P4.19g's recording. The engine clock is the pin's test seam (Clock.SetSourceForTesting), frozen and
    /// moved by hand, so a sleep, a timer wake and the reset throttle's one-second period are exact and the
    /// run is reproducible. Each section is its own harness, as the default and flood runs are, and the
    /// chat throttle is off so that only the reset throttle can put a script to sleep. Every section asserts
    /// the behavior the row names before it records what the engine did.
    /// </summary>
    private static string RunReset(string revision, bool yengine)
    {
        bool frozen = true;
        ulong now = (ulong)Environment.TickCount64;
        InWorldz.Phlox.Util.Clock.SetSourceForTesting(() => frozen ? now : (ulong)Environment.TickCount64);
        try
        {
            Section[] sections =
            {
                RunStateChange(yengine, ref now),
                RunTimer(yengine, ref now),
                RunGlobalsReset(yengine, ref now),
                RunResetStorm(yengine, ref now),
            };
            string engine = sections[0].Engine;
            foreach (Section section in sections)
                Require(section.Engine == engine, "the reset sections ran on different engines");
            Require(engine == "InWorldz.Phlox", "the reset run engine is " + engine);

            var sb = new StringBuilder();
            Line(sb, "pin " + revision);
            Line(sb, "engine " + engine);
            foreach (var (name, source) in ResetScripts)
                Line(sb, "script " + name + " " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(source))));
            foreach (Section section in sections) sb.Append(section.Body);
            return sb.ToString();
        }
        finally
        {
            InWorldz.Phlox.Util.Clock.SetSourceForTesting(null);
        }
    }

    /// <summary>reset.lsl: the four scripts, each behind a "// == &lt;name> ==" marker line.</summary>
    private static string ResetLsl()
    {
        var sb = new StringBuilder();
        foreach (var (name, source) in ResetScripts)
        {
            Line(sb, "// == " + name + " ==");
            sb.Append(source);
        }
        return sb.ToString();
    }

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

    /// <summary>
    /// The state change (PhloxExecutionScheduler.OnStateChange): state_exit then state_entry, the event
    /// queue cleared with the touches waiting on it, and the listens released. Three touch_start posts
    /// queue while the script sleeps in state_entry; the first one to wake changes the state, and the
    /// other two are cleared with the queue instead of running.
    /// </summary>
    private static Section RunStateChange(bool yengine, ref ulong now)
    {
        using var h = ResetHarness(yengine);
        UUID item = h.RezScript(ResetScripts[0].Source);
        var tap = new EventTap(h, item);
        var exe = ExeScheduler(h);
        if (!tap.PumpUntil(() => h.RunStateOf(item) == "Sleeping", Cap))
            throw new InvalidOperationException("the state-change script never slept: " + h.Diagnose(item));
        int armed = h.Engine.ListenManager.ListenCount;
        Require(armed == 1, "the state-change script has " + armed + " listens after state_entry");
        for (int i = 0; i < 3; i++)
            exe.PostEvent(item, new PostedEvent
            {
                EventType = SupportedEventList.Events.TOUCH_START,
                Args = new object[] { 1 },
            });
        if (!tap.PumpUntil(() => tap.Queue().Count == 3, Cap))
            throw new InvalidOperationException("the three touches never queued: " + h.Diagnose(item));

        now += 30_000;   // the llSleep(30.0) wake
        if (!tap.PumpUntil(() => CountSaid(h, "quiet") == 1 && h.RunStateOf(item) == "Waiting", Cap))
            throw new InvalidOperationException("the state change never finished: " + h.Diagnose(item));

        Require(h.Engine.ListenManager.ListenCount == 0, "listens survived the state change");
        Require(tap.Queue().Count == 0, "the event queue survived the state change");
        string[] said = ScriptLines(h);
        Require(said.SequenceEqual(new[] { "entry", "touched", "exit", "quiet" }),
            "the state change said [" + string.Join(",", said) + "]");
        string[] log = tap.Log.ToArray();
        Require(log[0] == "STATE_ENTRY ran", "the first event was not state_entry: " + string.Join(",", log));
        int exit = Array.FindIndex(log, e => e == "STATE_EXIT ran");
        int entry = Array.FindLastIndex(log, e => e == "STATE_ENTRY ran");
        Require(exit >= 0 && entry > exit, "state_exit did not run before state_entry: " + string.Join(",", log));
        Require(log.Count(e => e == "TOUCH_START dropped") == 2 && log.Count(e => e == "TOUCH_START ran") == 1,
            "the cleared touches are not two dropped and one ran: " + string.Join(",", log));

        var sb = new StringBuilder();
        Line(sb, "section state-change");
        Line(sb, "listens armed " + armed);
        Line(sb, "queued 3");
        for (int i = 1; i <= 3; i++) Line(sb, "queue " + i + " TOUCH_START");
        foreach (string e in log) Line(sb, "event " + e);
        foreach (string s in said) Line(sb, "said " + s);
        Line(sb, "listens after 0");
        Line(sb, "queue after 0");
        return new Section(h.Engine.Name, sb.ToString());
    }

    /// <summary>
    /// The timer across a state change (PhloxExecutionScheduler.FindEventHandler and CheckAndResetTimer):
    /// an armed timer carries into a new state that has timer() and is not re-armed into one that has
    /// none. The engine clock is moved by hand, so one 250 ms step is exactly one 0.2 s tick. Each tick's
    /// handler is captured as it runs, inside the pass that woke it, and its place in the event trace on
    /// each side of the two state changes is required before the section is recorded.
    /// </summary>
    private static Section RunTimer(bool yengine, ref ulong now)
    {
        using var h = ResetHarness(yengine);
        UUID item = h.RezScript(ResetScripts[1].Source);
        var tap = new EventTap(h, item);
        var exe = ExeScheduler(h);
        if (!tap.PumpUntil(() => CountSaid(h, "entry") == 1 && h.RunStateOf(item) == "Waiting", Cap))
            throw new InvalidOperationException("the timer script never started: " + h.Diagnose(item));
        int armed = TimerHandles(exe);
        Require(armed == 1, "the armed timer has " + armed + " handles");

        now += 250;
        if (!tap.PumpUntil(() => CountSaid(h, "tick") >= 1, Cap))
            throw new InvalidOperationException("the armed timer never ticked: " + h.Diagnose(item));
        Require(CountSaid(h, "tick") == 1, "one 250 ms step ticked " + CountSaid(h, "tick") + " times");

        Drive(h, "d:keep");
        if (!tap.PumpUntil(() => CountSaid(h, "withtimer") == 1, Cap))
            throw new InvalidOperationException("the state with timer() never ran: " + h.Diagnose(item));
        int kept = TimerHandles(exe);
        Require(kept == 1, "the timer was not re-armed into the state that has timer(): " + kept + " handles");
        now += 250;
        if (!tap.PumpUntil(() => CountSaid(h, "tick") >= 2, Cap))
            throw new InvalidOperationException("the carried timer never ticked in the state that has timer()");
        Require(CountSaid(h, "tick") == 2, "the carried timer ticked " + CountSaid(h, "tick") + " times in one step");

        Drive(h, "d:drop");
        if (!tap.PumpUntil(() => CountSaid(h, "notimer") == 1, Cap))
            throw new InvalidOperationException("the state without timer() never ran: " + h.Diagnose(item));
        int dropped = TimerHandles(exe);
        Require(dropped == 0, "the timer survived into the state without timer(): " + dropped + " handles");
        now += 1000;
        tap.PumpFor(TimeSpan.FromMilliseconds(300));
        Require(CountSaid(h, "tick") == 2, "the dropped timer ticked " + CountSaid(h, "tick") + " times in total");

        // The event trace carries each timer handler where it ran: the first tick before
        // the listen that changes to the state that keeps it, and the carried tick
        // between that state's state_entry and the listen that changes to the state
        // that drops it. A timer wake posts its event inside a DoWork pass and the
        // same pass delivers it (CheckSleepingScripts, ProcessEventQueue), so the tap
        // wraps the handler's Completed as it is posted (EventTap's post hook); the
        // position below is the completion order the scheduler really ran.
        string[] log = tap.Log.ToArray();
        var tickAt = new List<int>();
        for (int i = 0; i < log.Length; i++)
            if (log[i] == "TIMER ran") tickAt.Add(i);
        Require(tickAt.Count == 2 && !log.Contains("TIMER dropped"),
            "the timer trace is not two ran timer handlers: " + string.Join(",", log));
        int keepListen = Array.FindIndex(log, e => e == "LISTEN ran");
        Require(keepListen >= 0 && tickAt[0] < keepListen,
            "the first tick did not run before the state change that keeps the timer: " + string.Join(",", log));
        int withEntry = -1;
        for (int i = tickAt[0] + 1; i < log.Length; i++)
            if (log[i] == "STATE_ENTRY ran") { withEntry = i; break; }
        int dropListen = -1;
        for (int i = withEntry + 1; i < log.Length; i++)
            if (log[i] == "LISTEN ran") { dropListen = i; break; }
        Require(withEntry >= 0 && dropListen >= 0 && tickAt[1] > withEntry && tickAt[1] < dropListen,
            "the carried tick did not run between the state that has timer() and the next listen: "
            + string.Join(",", log));

        var sb = new StringBuilder();
        Line(sb, "section timer");
        Line(sb, "timers armed " + armed);
        Line(sb, "ticks after arm 1");
        Line(sb, "timers kept " + kept);
        Line(sb, "ticks after keep 2");
        Line(sb, "timers dropped " + dropped);
        Line(sb, "ticks after drop 2");
        foreach (string e in tap.Log) Line(sb, "event " + e);
        return new Section(h.Engine.Name, sb.ToString());
    }

    /// <summary>
    /// The reset (LSLSystemAPI.OnScriptReset and PhloxExecutionScheduler.ResetNow): a global does not
    /// survive llResetScript, and the events waiting on the queue are cleared with it. The script sleeps
    /// in a handler, two touches queue behind the sleep, and the handler's llResetScript clears them and
    /// starts the state again with the global back at its default.
    /// </summary>
    private static Section RunGlobalsReset(bool yengine, ref ulong now)
    {
        using var h = ResetHarness(yengine);
        UUID item = h.RezScript(ResetScripts[2].Source);
        var tap = new EventTap(h, item);
        var exe = ExeScheduler(h);
        if (!tap.PumpUntil(() => CountSaid(h, "entry g 0") == 1 && h.RunStateOf(item) == "Waiting", Cap))
            throw new InvalidOperationException("the globals script never started: " + h.Diagnose(item));

        Drive(h, "d:set");
        if (!tap.PumpUntil(() => CountSaid(h, "set 42") == 1, Cap))
            throw new InvalidOperationException("the global was never set: " + h.Diagnose(item));

        Drive(h, "d:go");
        if (!tap.PumpUntil(() => CountSaid(h, "busy") == 1 && h.RunStateOf(item) == "Sleeping", Cap))
            throw new InvalidOperationException("the busy handler never slept: " + h.Diagnose(item));
        var signalled = new bool[2];
        for (int i = 0; i < 2; i++)
        {
            int slot = i;
            exe.PostEvent(item, new PostedEvent
            {
                EventType = SupportedEventList.Events.TOUCH_START,
                Args = new object[] { 1 },
                Completed = () => Volatile.Write(ref signalled[slot], true),
            });
        }
        if (!tap.PumpUntil(() => tap.Queue().Count == 2, Cap))
            throw new InvalidOperationException("the two touches never queued: " + h.Diagnose(item));

        now += 1000;   // the llSleep(1.0) wake, into the llResetScript
        if (!tap.PumpUntil(() => CountSaid(h, "entry g 0") == 2
                && Volatile.Read(ref signalled[0]) && Volatile.Read(ref signalled[1]), Cap))
            throw new InvalidOperationException("the reset never finished: " + h.Diagnose(item));

        Require(CountSaid(h, "touched") == 0, "a queued touch ran after the reset");
        Require(ResetSleeps(h, item) == 0, "one reset was throttled");
        string[] said = ScriptLines(h);
        Require(said.SequenceEqual(new[] { "entry g 0", "set 42", "busy", "entry g 0" }),
            "the reset said [" + string.Join(",", said) + "]");

        var sb = new StringBuilder();
        Line(sb, "section globals-reset");
        Line(sb, "said entry g 0");
        Line(sb, "said set 42");
        Line(sb, "said busy");
        Line(sb, "queued 2");
        Line(sb, "queue 1 TOUCH_START");
        Line(sb, "queue 2 TOUCH_START");
        Line(sb, "cleared 2");
        Line(sb, "said entry g 0");
        Line(sb, "touched 0");
        Line(sb, "reset-sleeps 0");
        foreach (string e in tap.Log) Line(sb, "event " + e);
        return new Section(h.Engine.Name, sb.ToString());
    }

    /// <summary>
    /// The reset throttle (LSLSystemAPI.ThrottleScriptResets): more than 5 resets in one second of the
    /// engine clock and the sixth sleeps 5 s before its fresh state_entry, with one warning on the debug
    /// channel. The clock is frozen for the whole storm, so all six resets fall in one second, and is then
    /// moved by hand to show the sleep lasts the full 5 s.
    /// </summary>
    private static Section RunResetStorm(bool yengine, ref ulong now)
    {
        using var h = ResetHarness(yengine);
        UUID item = h.RezScript(ResetScripts[3].Source);
        var tap = new EventTap(h, item);
        if (!tap.PumpUntil(() => CountSaid(h, "entry") == 1 && h.RunStateOf(item) == "Waiting", Cap))
            throw new InvalidOperationException("the storm script never started: " + h.Diagnose(item));
        Require(ResetSleeps(h, item) == 0, "the storm script slept before the storm");

        for (int i = 1; i <= 5; i++)
        {
            Drive(h, "d:reset");
            if (!tap.PumpUntil(() => CountSaid(h, "entry") == i + 1, Cap))
                throw new InvalidOperationException(
                    "reset " + i + " never ran a fresh state_entry: " + h.Diagnose(item));
        }

        Drive(h, "d:reset");   // the sixth in the same frozen second
        if (!tap.PumpUntil(() => ResetSleeps(h, item) > 0 || h.RunStateOf(item) == "Sleeping", Cap))
            throw new InvalidOperationException("the sixth reset was not throttled: " + h.Diagnose(item));
        var state = (RuntimeState)h.StateOf(item);
        ulong wake = state.NextWakeup - InWorldz.Phlox.Util.Clock.Now;
        Require(ResetSleeps(h, item) == 1, "reset sleeps: " + ResetSleeps(h, item));
        Require(wake == 5000, "the throttle wake is " + wake + " ms, not 5000");
        Require(h.RunStateOf(item) == "Sleeping", "the throttled script is " + h.RunStateOf(item));
        int warnings = h.SaidOn.Count(s => s.Channel == 0x7FFFFFFF && s.Message.Contains("too frequently"));
        Require(warnings == 1, "the storm warned " + warnings + " times, not once");
        int entries = CountSaid(h, "entry");
        Require(entries == 6, "the sixth reset ran state_entry before its sleep: " + entries + " entries");

        now += 4999;
        tap.PumpFor(TimeSpan.FromMilliseconds(300));
        Require(h.RunStateOf(item) == "Sleeping", "the script woke before the 5 s were up");
        Require(CountSaid(h, "entry") == 6, "state_entry ran before the 5 s were up");
        now += 1;
        if (!tap.PumpUntil(() => CountSaid(h, "entry") == 7, Cap))
            throw new InvalidOperationException("the script never woke from the throttle: " + h.Diagnose(item));

        var sb = new StringBuilder();
        Line(sb, "section reset-storm");
        Line(sb, "reset-sleeps before 0");
        Line(sb, "resets 6");
        Line(sb, "throttled-at 6");
        Line(sb, "reset-sleeps 1");
        Line(sb, "runstate Sleeping");
        Line(sb, "wake 5000");
        Line(sb, "warned " + (warnings == 1 ? "yes" : "no"));
        Line(sb, "warned-count " + warnings);
        Line(sb, "entries 6");
        Line(sb, "entries after wake 7");
        return new Section(h.Engine.Name, sb.ToString());
    }

    // ── The permission grants ─────────────────────────────────────────────────

    /// <summary>
    /// P4.19h: the same gated call twice. With the mask empty the pin refuses
    /// llTakeControls and shouts its text on DEBUG_CHANNEL (ShoutError,
    /// LSLSystemAPI.cs). The script then asks its owner for
    /// PERMISSION_TAKE_CONTROLS; the pin hooks the owner's client and sends the
    /// question (SendScriptQuestion, which the TestClient records), the owner
    /// answers with exactly what was asked (FireScriptAnswer, the viewer's
    /// ScriptAnswerYes path), and the pin grants the bit and posts
    /// run_time_permissions. The second llTakeControls proceeds and leaves the
    /// Control record (RuntimeState.MiscAttr.Control) the take writes. The
    /// granter line carries the granter the engine noted for the answer
    /// (NoteItemGrant notes it in the script's state), not the recorder's input
    /// constant, so the recording is evidence the pin attributed the grant to
    /// the owner that answered.
    /// </summary>
    private static string RunPermissions(string revision, bool yengine)
    {
        using var h = new SchedulerHarness(withYEngine: yengine);
        RequireEngines(h, yengine);

        var part = new SceneObjectPart(Owner, PrimitiveBaseShape.Default, Vector3.Zero, Quaternion.Identity, Vector3.Zero)
        {
            Name = PrimName,
            UUID = Source,
            Scale = Vector3.One,
        };
        var group = new SceneObjectGroup(part);
        h.Scene.AddNewSceneObject(group, false);
        group.AbsolutePosition = PrimAt;

        // The owner answers as a resident, so the grant has a granter the scene knows.
        var granter = Viewer(h, Owner, GranterAt);

        UUID item = h.RezScriptInto(part, PermissionsScript);
        var tap = new EventTap(h, item);
        if (!tap.PumpUntil(
                () => tap.Finished(SupportedEventList.Events.STATE_ENTRY) && Questions(granter).Count > 0, Cap))
            throw new InvalidOperationException("the permission script did not finish state_entry: " + h.Diagnose(item));

        List<(UUID TaskID, UUID ItemID, int Question)> asked = Questions(granter);
        if (asked.Count != 1)
            throw new InvalidOperationException("the pin asked " + asked.Count + " questions, not one");
        (UUID taskID, UUID itemID, int question) = asked[0];
        if (taskID != Source || question != global::Phlox.ScriptEngine.SlConst.PERMISSION_TAKE_CONTROLS)
            throw new InvalidOperationException(
                "the question is not the prim's TAKE_CONTROLS request: " + taskID + " " + question);

        // The viewer allows exactly what the pin asked.
        granter.FireScriptAnswer(taskID, itemID, question);
        if (!tap.PumpUntil(() => tap.Finished(SupportedEventList.Events.RUN_TIME_PERMISSIONS), Cap))
            throw new InvalidOperationException("run_time_permissions did not run: " + h.Diagnose(item));
        // A fixed window after it, as the default run takes, so nothing later is left out.
        tap.PumpFor(TimeSpan.FromMilliseconds(500));
        if (h.RunStateOf(item) != "Waiting")
            throw new InvalidOperationException("the permission script is " + h.RunStateOf(item));

        // The Control record the proceeded call writes: controls, accept, pass_on.
        object state = h.StateOf(item) ?? throw new InvalidOperationException("the script has no state");
        var misc = (IDictionary)state.GetType().GetField("MiscAttributes")!.GetValue(state)!;
        int control = (int)RuntimeState.MiscAttr.Control;
        if (!misc.Contains(control))
            throw new InvalidOperationException("the granted call left no Control record");
        var record = (object[])misc[control]!;
        if (record.Length != 3)
            throw new InvalidOperationException("the Control record holds " + record.Length + " values, not three");

        // The granter the engine noted for the answer: PermsChange stores the
        // answering client's agent id on the item (LSLSystemAPI.cs 3317), and
        // GrantChanged notes the grant in the script's state through
        // NoteItemGrant (LSLSystemAPI.cs 1285). The granter line below carries
        // this observed value, not the recorder's input constant, so the
        // recording is evidence the pin attributed the grant to the owner that
        // answered; were the engine to attribute it elsewhere, the line would
        // record that and the match test's granter assertion would go red.
        object noted = state.GetType().GetField("PermsGranter")?.GetValue(state);
        string notedGranter = noted as string;
        if (string.IsNullOrEmpty(notedGranter))
            throw new InvalidOperationException("the engine noted no granter for the grant");

        var sb = new StringBuilder();
        Line(sb, "pin " + revision);
        Line(sb, "engine " + h.Engine.Name);
        Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(PermissionsScript))));
        Line(sb, "prim " + PrimName + " " + Source + " owner " + Owner + " at " + V(PrimAt));
        Line(sb, "granter " + notedGranter + " at " + V(GranterAt));
        foreach (string e in tap.Log) Line(sb, "event " + e);
        foreach (var (channel, message) in h.SaidOn) Line(sb, "said " + channel + " " + Hex(Encoding.UTF8.GetBytes(message)));
        Line(sb, "question " + taskID + " " + question);
        Line(sb, "answer " + question);
        Line(sb, "controls " + record[0] + " " + record[1] + " " + record[2]);
        Line(sb, "queue " + tap.Queue().Count);
        return sb.ToString();
    }

    // ── The P4.F1.2 conversion cases ──────────────────────────────────────────

    private static string RunIntValues(string revision, bool yengine) =>
        RunSaidCases(revision, yengine, "int", IntScript(), IntCases.Length);

    /// <summary>
    /// One run of a said-case script: rez <paramref name="source"/> in a prim with the pin's ChatModule, pump until
    /// it said <paramref name="count"/> lines and waits, and record every line. <paramref name="what"/> names the
    /// script in the errors.
    /// </summary>
    private static string RunSaidCases(string revision, bool yengine, string what, string source, int count)
    {
        using var h = new SchedulerHarness(cfg => cfg.AddConfig("Chat"), withYEngine: yengine);
        RequireEngines(h, yengine);
        SceneHelpers.SetupSceneModules(h.Scene, h.Config, new ChatModule());

        var part = new SceneObjectPart(Owner, PrimitiveBaseShape.Default, Vector3.Zero, Quaternion.Identity, Vector3.Zero)
        {
            Name = PrimName,
            UUID = Source,
            Scale = Vector3.One,
        };
        var group = new SceneObjectGroup(part);
        h.Scene.AddNewSceneObject(group, false);
        group.AbsolutePosition = PrimAt;

        UUID item = h.RezScriptInto(part, source);
        var tap = new EventTap(h, item);
        if (!tap.PumpUntil(() => h.SaidOn.Count >= count && h.RunStateOf(item) == "Waiting", Cap))
            throw new InvalidOperationException("the " + what + " script did not say every case: " + h.Diagnose(item));
        // A fixed window after it, so a line that comes later is recorded too.
        tap.PumpFor(TimeSpan.FromMilliseconds(500));
        if (h.RunStateOf(item) != "Waiting")
            throw new InvalidOperationException("the " + what + " script is " + h.RunStateOf(item));
        if (h.SaidOn.Count != count)
            throw new InvalidOperationException($"the {what} script said {h.SaidOn.Count} lines, not {count}");

        var sb = new StringBuilder();
        Line(sb, "pin " + revision);
        Line(sb, "engine " + h.Engine.Name);
        Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(source))));
        foreach (var (channel, message) in h.SaidOn)
        {
            if (channel != 0)
                throw new InvalidOperationException("the " + what + " script said on channel " + channel);
            Line(sb, "said " + channel + " " + Hex(Encoding.UTF8.GetBytes(message)));
        }
        Line(sb, "queue " + tap.Queue().Count);
        return sb.ToString();
    }

    private static string RunIntKill(string revision, bool yengine)
    {
        using var h = new SchedulerHarness(withYEngine: yengine);
        RequireEngines(h, yengine);

        // RezScript rez's into the harness prim and takes the asset id, so
        // the kill shout the pin records — TerminateWithError speaks the
        // script's asset key (PhloxExecutionScheduler.cs 3475) — carries the
        // fixed key below and the recording reproduces.
        UUID item = h.RezScript(KillScript, KillAsset);
        var tap = new EventTap(h, item);
        if (!tap.PumpUntil(() => h.RunStateOf(item) == "Killed", Cap))
            throw new InvalidOperationException("the kill script was not killed: " + h.Diagnose(item));
        // A fixed window after it, so chat that comes later is recorded too.
        tap.PumpFor(TimeSpan.FromMilliseconds(500));

        // The stop the pin records for the dead script: RunState Killed, the
        // GeneralEnable flag off, and the termination reason the engine's
        // message (TerminateWithError, PhloxExecutionScheduler.cs 3452-3476).
        string status = h.StatusOf(item);
        if (!status.Contains("RunState=Killed") || !status.Contains("GeneralEnable=False") ||
            !status.Contains("terminated=Attempted to divide by zero."))
            throw new InvalidOperationException("the killed script's status is " + status);
        bool onRunQueue = h.IsOnRunQueue(item);
        if (onRunQueue)
            throw new InvalidOperationException("the killed script is still on the run queue");

        // Exactly two lines of chat: the "before" say and the shout on
        // DEBUG_CHANNEL. "after" was never said — the script died before it.
        if (h.SaidOn.Count != 2)
            throw new InvalidOperationException($"the kill run said {h.SaidOn.Count} lines, not two");
        var (firstChannel, firstMessage) = h.SaidOn[0];
        if (firstChannel != 0 || firstMessage != "before")
            throw new InvalidOperationException($"the first say is {firstChannel} {firstMessage}");
        var (shoutChannel, shoutMessage) = h.SaidOn[1];
        if (shoutChannel != global::Phlox.ScriptEngine.SlConst.DEBUG_CHANNEL)
            throw new InvalidOperationException("the kill shout is on channel " + shoutChannel);
        string expected =
            "Script error: Script " + KillAsset +
            " encountered a problem and was stopped: Attempted to divide by zero.";
        if (shoutMessage != expected)
            throw new InvalidOperationException("the kill shout is " + shoutMessage);

        var sb = new StringBuilder();
        Line(sb, "pin " + revision);
        Line(sb, "engine " + h.Engine.Name);
        Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(KillScript))));
        Line(sb, "asset " + KillAsset);
        foreach (var (channel, message) in h.SaidOn)
            Line(sb, "said " + channel + " " + Hex(Encoding.UTF8.GetBytes(message)));
        Line(sb, "status " + status);
        Line(sb, "on-run-queue " + (onRunQueue ? "true" : "false"));
        Line(sb, "queue " + tap.Queue().Count);
        return sb.ToString();
    }

    /// <summary>The permission questions the pin sent to this viewer, as recorded.</summary>
    private static List<(UUID TaskID, UUID ItemID, int Question)> Questions(TestClient client)
    {
        lock (client.ScriptQuestions) return client.ScriptQuestions.ToList();
    }

    /// <summary>
    /// One lone-surrogate script (P4.F2.6). It dies in the JSON call; the
    /// recording holds the marker say, the stopped state, the terminated reason
    /// and the shout TerminateWithError makes
    /// (PhloxExecutionScheduler.cs 3452-3476, LSLSystemAPI.cs 658-662).
    /// </summary>
    private static string RunJsonDies(string revision, bool yengine, string script, UUID asset, UUID rezzedItem)
    {
        using var h = new SchedulerHarness(withYEngine: yengine);
        RequireEngines(h, yengine);
        UUID itemId = h.RezScript(script, asset, rezzedItem);
        if (!h.PumpUntil(() => h.RunStateOf(itemId) == "Killed", Cap))
            throw new InvalidOperationException(
                "the lone-surrogate script did not die: " + h.Diagnose(itemId) + DiagnoseLoader(h.Loader, itemId));
        h.PumpFor(TimeSpan.FromMilliseconds(200));
        if (h.RunStateOf(itemId) != "Killed")
            throw new InvalidOperationException("the lone-surrogate script woke: " + h.RunStateOf(itemId));
        string status = h.StatusOf(itemId);
        int at = status.IndexOf("terminated=", StringComparison.Ordinal);
        if (at < 0) throw new InvalidOperationException("the status has no terminated reason: " + status);
        string reason = status.Substring(at + "terminated=".Length);
        if (reason == "-") throw new InvalidOperationException("the script died without a reason");
        var markers = h.SaidOn.Where(s => s.Channel != DebugChannel).ToArray();
        var errors = h.SaidOn.Where(s => s.Channel == DebugChannel).ToArray();
        if (errors.Length != 1)
            throw new InvalidOperationException("expected one error shout, found " + errors.Length);
        var sb = new StringBuilder();
        Line(sb, "pin " + revision);
        Line(sb, "engine " + h.Engine.Name);
        Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(script))));
        Line(sb, "asset " + asset);
        Line(sb, "item " + itemId);
        foreach (var (_, message) in markers) Line(sb, "say " + Hex(Encoding.UTF8.GetBytes(message)));
        Line(sb, "state Killed");
        Line(sb, "terminated " + reason);
        Line(sb, "error " + Hex(Encoding.UTF8.GetBytes(errors[0].Message)));
        return sb.ToString();
    }

    /// <summary>Whether the script left its first event: waiting, or stopped for good.</summary>
    private static bool Settled(SchedulerHarness h, UUID item)
    {
        string state = h.RunStateOf(item);
        return state == "Waiting" || state == "Killed";
    }

    /// <summary>
    /// The loader's own view of one item, past what the harness's Diagnose shows: whether a load
    /// was posted for it, where its compile job sits, and the compile outcome the editor would get
    /// (WaitForCompileErrors answers null when Phlox has no load of the item). Read-only reflection
    /// over the pin's internals.
    /// </summary>
    private static string DiagnoseLoader(object loader, UUID item)
    {
        var type = loader.GetType();
        const BindingFlags flags = BindingFlags.NonPublic | BindingFlags.Instance;
        var sb = new StringBuilder(" loader:");
        var latest = type.GetField("m_LatestSerial", flags)?.GetValue(loader) as System.Collections.IDictionary;
        sb.Append($" posted={(latest is not null && latest.Contains(item))}");
        sb.Append($" compilesOutstanding={type.GetField("m_CompilesOutstanding", flags)?.GetValue(loader)}");
        sb.Append($" inFlight={(type.GetField("m_InFlight", flags)?.GetValue(loader) as System.Collections.ICollection)?.Count ?? -1}");
        sb.Append($" deferredByPrim={(type.GetField("m_DeferredByPrim", flags)?.GetValue(loader) as System.Collections.ICollection)?.Count ?? -1}");
        var wfce = type.GetMethod("WaitForCompileErrors", flags);
        object? outcome = wfce?.Invoke(loader, new object[] { item, TimeSpan.FromSeconds(3) });
        sb.Append(outcome is null
            ? " outcome=null"
            : outcome is System.Collections.Generic.List<string> errors
                ? $" outcome=[{string.Join("; ", errors)}]"
                : $" outcome={outcome}");
        return sb.ToString();
    }

    // ── The minimum event delay (P4.19f) ──────────────────────────────────────

    /// <summary>
    /// One delivery step of the min-delay run: the ms elapsed since the arrival
    /// changed's handler start armed the floor, the events the engine completed
    /// in the step in completion order, and the queue the step left.
    /// </summary>
    private sealed record Step(long Elapsed, List<string> Released, int Queue);

    /// <summary>
    /// P4.19f's recording: a `touch` inside the llMinEventDelay window stays
    /// queued, and a scale or position `changed` stays queued too (Phlox's
    /// MinDelayHolds branch queues instead of dropping - the wiki is the parity
    /// rule, Q1/D124; YEngine drops both, and its drops are recorded there, not
    /// here). The engine clock is the pin's test seam, frozen and moved by hand
    /// as the reset run moves it, so the 500 ms floor of llMinEventDelay(0.5)
    /// and every step of the delivery are exact. The chat throttle is off for
    /// the frozen clock's sake, as the reset run turns it off: llSay's 15 ms
    /// pause would put the script to sleep on a clock that never wakes it.
    /// <para>
    /// What arms the floor is the script's own start: the load posts the
    /// changed bits the load's state source brings (ArrivalChange - the harness
    /// rezzes with StateSource 0, the region start's, which brings
    /// CHANGED_REGION_START), to a script that carries a changed handler, and
    /// that handler's start is the first handler start after state_entry set
    /// the floor: ArmMinDelay arms it 500 ms out. The recording keeps the
    /// arming as the offset from the frozen clock, not the raw time - the raw
    /// value is the machine's uptime.
    /// </para>
    /// <para>
    /// Every stimulus arrives the way the region sends it: the touches through
    /// the scene's own grab path (EventManager.TriggerObjectGrab into the
    /// engine's OnObjectGrab), the scale change through the part's Scale setter
    /// (SceneObjectPart.cs 1252-1273, Changed.SCALE) and the position change
    /// through the group's AbsolutePosition setter (SceneObjectGroup.cs 991-999,
    /// Changed.POSITION); each reaches the scheduler through the engine's
    /// per-prim lane as an event the script's handlers read. The object events
    /// the scene raises run on a thread pool work item, so every stimulus is
    /// followed by a wait for the lane to drain (ObjectPostsInFlight, the seam
    /// the engine exposes for exactly this) before the pump reads the queue: a
    /// handler must never run before the tap wrapped its Completed.
    /// </para>
    /// <para>
    /// The floor, the armed wake, the held queue and the changed masks are read
    /// from the engine's own state (RuntimeState.MinEventDelayMs and
    /// NextEventAllowedOn, the queued PostedEvents' Args, m_MinDelayHandles),
    /// never written from the recorder's constants. The delivery schedule is
    /// recorded as data - what each frozen-clock step released and left queued -
    /// and the run asserts only the row's facts: the three stimuli queue, none
    /// runs inside the window, the first delivery is at the floor's expiry, all
    /// three are delivered in post order, none is dropped, and the queue ends
    /// empty.
    /// </para>
    /// </summary>
    private static string RunMinDelay(string revision, bool yengine)
    {
        bool frozen = true;
        ulong now = (ulong)Environment.TickCount64;
        InWorldz.Phlox.Util.Clock.SetSourceForTesting(() => frozen ? now : (ulong)Environment.TickCount64);
        try
        {
            // The chat throttle is off, for the same reason the reset run turns
            // it off: llSay's 15 ms pause (LSLSystemAPI.cs 260, ChatThrottle at
            // PhloxEngine.cs 184-185) puts the script to sleep, and a frozen
            // clock never wakes a sleep, so the entry say would leave the script
            // Sleeping forever. The pause is orthogonal to the minimum event
            // delay: no recorded value below depends on it.
            using var h = new SchedulerHarness(
                cfg => cfg.Configs["InWorldz.Phlox"].Set("ChatThrottle", "false"),
                withYEngine: yengine);
            RequireEngines(h, yengine);
            RequireMd(h.Engine.Name == "InWorldz.Phlox", "the min-delay run engine is " + h.Engine.Name);

            UUID item = h.RezScript(MinDelayScript);
            var tap = new EventTap(h, item);
            var exe = ExeScheduler(h);

            // state_entry sets the floor and says the entry. The load also posts
            // the script's arrival changed - the bits a script's start brings
            // from its state source (the harness rezzes with StateSource 0, the
            // region start's, which brings CHANGED_REGION_START) - and the
            // arrival changed's handler start is the first handler start after
            // the floor was set: it arms the floor (ArmMinDelay). Wait for the
            // trace to settle on those two events before reading the floor.
            if (!tap.PumpUntil(() => CountSaid(h, "entry") == 1 && h.RunStateOf(item) == "Waiting", Cap))
                throw new InvalidOperationException("the min-delay script never started: " + h.Diagnose(item));
            if (!tap.PumpUntil(() => tap.Log.Count() == 2 && h.Engine.ObjectPostsInFlight == 0, Cap))
                throw new InvalidOperationException("the script's start did not settle on state_entry and its arrival changed: ["
                    + string.Join("|", tap.Log) + "] " + h.Diagnose(item));
            // The interpreter's state is read once the script has started: before
            // the first pump the loader may not have compiled the script yet and
            // StateOf is null (the permission run guards the same way).
            RuntimeState state = (RuntimeState)(h.StateOf(item)
                ?? throw new InvalidOperationException("the min-delay script has no state: " + h.Diagnose(item)));
            int floor = state.MinEventDelayMs;
            RequireMd(floor == 500, "the engine holds a floor of " + floor + " ms, not 500");
            // The arrival changed's handler start armed the floor. The recording
            // keeps the offset from the frozen clock, not the raw time: the raw
            // value is the machine's uptime, the offset the engine's 500 ms.
            ulong armedOffset = state.NextEventAllowedOn - InWorldz.Phlox.Util.Clock.Now;
            RequireMd(armedOffset == 500, "the arrival changed's handler start armed the floor " + armedOffset + " ms out, not 500");
            RequireMd(MinDelayWakes(exe) == 0, "a min-delay wake is armed before the window holds an event");
            // The frozen clock's reading when the floor was armed: every step's
            // elapsed is measured from here.
            ulong armedAt = InWorldz.Phlox.Util.Clock.Now;

            // The arrival changed's mask, from the posted event's own argument,
            // and the script's own reading of it.
            List<int> changedMasks = tap.ChangedMasks;
            RequireMd(changedMasks.Count == 1, "the script's start brought " + changedMasks.Count + " changed events, not one");
            int arrivalMask = changedMasks[0];
            RequireMd(CountSaid(h, "changed " + arrivalMask.ToString(CultureInfo.InvariantCulture)) == 1,
                "the script did not say the arrival changed's mask " + arrivalMask);

            // Stimulus 1: a touch, the scene's grab path. The arrival changed's
            // handler start armed the floor, so this touch is inside the window:
            // it stays queued (the MinDelayHolds branch), not run.
            int settled = tap.Log.Count();
            h.TouchViaScene();
            LanesDrained(h.Engine);
            if (!tap.PumpUntil(() => tap.Queue().Count == 1, Cap))
                throw new InvalidOperationException("the touch inside the window never queued: " + h.Diagnose(item));
            RequireQueueHolds(tap, 0, SupportedEventList.Events.TOUCH_START, null);

            // Stimulus 2: a scale change, the part's Scale setter (Changed.SCALE,
            // 8). YEngine drops a scale-only changed inside the window; Phlox
            // queues it.
            h.Prim.Scale = new Vector3(2, 1, 1);
            LanesDrained(h.Engine);
            if (!tap.PumpUntil(() => tap.Queue().Count == 2, Cap))
                throw new InvalidOperationException("the scale changed inside the window never queued: " + h.Diagnose(item));
            RequireQueueHolds(tap, 1, SupportedEventList.Events.CHANGED, 8);

            // Stimulus 3: a position change, the group's AbsolutePosition setter
            // (Changed.POSITION, 32768), one metre inside the region.
            SceneObjectGroup group = h.Prim.ParentGroup;
            Vector3 moved = group.AbsolutePosition + new Vector3(0, 1, 0);
            RequireMd(h.Scene.PositionIsInCurrentRegion(moved), "the position stimulus leaves the region: " + moved);
            group.AbsolutePosition = moved;
            LanesDrained(h.Engine);
            if (!tap.PumpUntil(() => tap.Queue().Count == 3, Cap))
                throw new InvalidOperationException("the position changed inside the window never queued: " + h.Diagnose(item));
            RequireQueueHolds(tap, 2, SupportedEventList.Events.CHANGED, 32768);

            // The held queue as the engine holds it, front first: the types and
            // the changed masks read from the queued PostedEvents.
            List<string> heldRows = new();
            foreach (PostedEvent evt in tap.Queue())
            {
                heldRows.Add(evt.EventType == SupportedEventList.Events.CHANGED
                    ? "queue " + (heldRows.Count + 1) + " " + evt.EventType + " "
                        + Convert.ToInt32(evt.Args[0], CultureInfo.InvariantCulture)
                    : "queue " + (heldRows.Count + 1) + " " + evt.EventType);
            }

            // The window holds all three, and the engine armed one heap wake to
            // deliver them without a poke (TrackMinDelayWake).
            int wakes = MinDelayWakes(exe);
            RequireMd(wakes == 1, "the held window armed " + wakes + " wakes, not one");
            RequireMd(!AnythingRan(tap, settled), "an event ran inside the window");

            // The window's edge: one ms before the floor expires nothing is
            // delivered (MinDelayHolds holds while Now is below the armed time).
            now += 499;
            tap.PumpFor(TimeSpan.FromMilliseconds(300));
            RequireMd(tap.Queue().Count == 3, "the held queue left " + tap.Queue().Count + " events one ms before the floor expires");
            RequireMd(!AnythingRan(tap, settled), "an event ran one ms before the floor expires");

            // The floor's expiry and beyond: each step moves the clock and
            // records what the engine delivered and what is left queued. The
            // heap wake delivers the held events (CheckSleepingScripts' MinDelay
            // case); the schedule below is what the engine did, not a plan.
            var steps = new List<Step>();
            string[] seen = tap.Log.ToArray();
            int guard = 0;
            while (tap.Queue().Count > 0 && guard < 8)
            {
                now += guard == 0 ? 1UL : 500UL;
                guard++;
                tap.PumpFor(TimeSpan.FromMilliseconds(300));
                string[] log = tap.Log.ToArray();
                var released = new List<string>();
                foreach (string e in log.Skip(seen.Length))
                {
                    RequireMd(e.EndsWith(" ran"), "the delivery did not run an event: " + e);
                    released.Add(e.Split(' ')[0]);
                }
                seen = log;
                steps.Add(new Step((long)(InWorldz.Phlox.Util.Clock.Now - armedAt), released, tap.Queue().Count));
            }

            RequireMd(tap.Queue().Count == 0, "the held queue still holds " + tap.Queue().Count + " events after the steps");
            RequireMd(steps.Count >= 1 && steps[0].Elapsed == 500 && steps[0].Released.Count > 0,
                "the first delivery was not at the floor's expiry: " + Describe(steps));
            RequireMd(steps.Sum(s => s.Released.Count) == 3,
                "the delivery released " + steps.Sum(s => s.Released.Count) + " events, not the three held: " + Describe(steps));
            RequireMd(h.RunStateOf(item) == "Waiting", "the script ended " + h.RunStateOf(item));

            string[] log2 = tap.Log.ToArray();
            RequireMd(!log2.Any(e => e.EndsWith(" dropped")), "an event was dropped: " + string.Join(",", log2));
            RequireMd(log2.SequenceEqual(new[] { "STATE_ENTRY ran", "CHANGED ran", "TOUCH_START ran", "CHANGED ran", "CHANGED ran" }),
                "the event trace is " + string.Join(",", log2));
            string[] said = ScriptLines(h);
            RequireMd(said.SequenceEqual(new[] { "entry", "changed " + arrivalMask.ToString(CultureInfo.InvariantCulture), "touch 1", "changed 8", "changed 32768" }),
                "the script said [" + string.Join(",", said) + "]");

            // The recorded lines, from the values observed above.
            var sb = new StringBuilder();
            Line(sb, "pin " + revision);
            Line(sb, "engine " + h.Engine.Name);
            Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(MinDelayScript))));
            Line(sb, "floor " + floor);
            Line(sb, "floor armed " + armedOffset);
            Line(sb, "arrival changed " + arrivalMask);
            Line(sb, "stimulus 1 touch queued");
            Line(sb, "stimulus 2 scale queued");
            Line(sb, "stimulus 3 position queued");
            foreach (string row in heldRows) Line(sb, row);
            Line(sb, "wake armed " + wakes);
            Line(sb, "held 499 queued 3");
            Line(sb, "held 499 ran 0");
            foreach (Step step in steps)
                Line(sb, "step " + step.Elapsed + " released " + (step.Released.Count == 0 ? "none" : string.Join(" ", step.Released))
                    + " queue " + step.Queue);
            foreach (string e in tap.Log) Line(sb, "event " + e);
            foreach (var (channel, message) in h.SaidOn) Line(sb, "said " + channel + " " + Hex(Encoding.UTF8.GetBytes(message)));
            Line(sb, "queue " + tap.Queue().Count);
            Line(sb, "runstate " + h.RunStateOf(item));
            return sb.ToString();
        }
        finally
        {
            InWorldz.Phlox.Util.Clock.SetSourceForTesting(null);
        }
    }

    /// <summary>True when any of the three held events has run: the engine's
    /// trace grew past the script's start (state_entry and its arrival changed).</summary>
    private static bool AnythingRan(EventTap tap, int settled)
        => tap.Log.Count() > settled;

    /// <summary>
    /// The queue's event <paramref name="index"/> (0-based, front first) is the
    /// type given, and for a changed event the mask the engine posted in it -
    /// read from the queued PostedEvent, not from the recorder.
    /// </summary>
    private static void RequireQueueHolds(EventTap tap, int index, SupportedEventList.Events type, int? mask)
    {
        List<PostedEvent> queue = tap.Queue();
        RequireMd(index < queue.Count, "the queue holds " + queue.Count + " events, not one at " + (index + 1));
        PostedEvent evt = queue[index];
        RequireMd(evt.EventType == type, "queue " + (index + 1) + " is " + evt.EventType + ", not " + type);
        if (mask is not null)
        {
            RequireMd(evt.Args != null && evt.Args.Length == 1,
                "the changed event carries " + (evt.Args?.Length ?? 0) + " args, not one");
            int got = Convert.ToInt32(evt.Args[0], CultureInfo.InvariantCulture);
            RequireMd(got == mask, "the changed event's mask is " + got + ", not " + mask);
        }
    }

    /// <summary>The min-delay run's assertion failure, named for the run.</summary>
    private static void RequireMd(bool ok, string problem)
    {
        if (!ok) throw new InvalidOperationException("script oracle min-delay run: " + problem);
    }

    private static string Describe(List<Step> steps)
        => string.Join(";", steps.Select(s => s.Elapsed + ":" + string.Join(",", s.Released) + ":q" + s.Queue));

    // ── The service-call lane (P4.19n) ────────────────────────────────────────

    // The users the service run asks about, at fixed ids so the recording is reproducible. The
    // parked and deadline-first sections ask for the first two; the async-cap section for the eight.
    private static readonly UUID ServiceFirst = new("5a5a5a5a-0000-4000-8000-00000000a270");
    private static readonly UUID ServiceSecond = new("5a5a5a5a-0000-4000-8000-00000000b270");
    private static readonly UUID[] ServiceLane =
    {
        new("5a5a5a5a-0000-4000-8000-00000000c270"),
        new("5a5a5a5a-0000-4000-8000-00000000d270"),
        new("5a5a5a5a-0000-4000-8000-00000000e270"),
        new("5a5a5a5a-0000-4000-8000-00000000f270"),
        new("5a5a5a5a-0000-4000-8000-00000000a271"),
        new("5a5a5a5a-0000-4000-8000-00000000b271"),
        new("5a5a5a5a-0000-4000-8000-00000000c271"),
        new("5a5a5a5a-0000-4000-8000-00000000d271"),
    };

    // The scripts the service run drives. service.lsl holds them one after another behind a
    // "// == <name> ==" marker line; the recording hashes each body.
    private static string ParkedScript()
        => "default {\n"
           + "    state_entry() {\n"
           + "        llSay(0, \"ask\");\n"
           + "        string n = iwGetAgentData(\"" + ServiceFirst + "\", DATA_NAME);\n"
           + "        llSay(0, \"got [\" + n + \"]\");\n"
           + "        llSay(0, \"done\");\n"
           + "    }\n"
           + "}\n";

    private static string DeadlineFirstScript()
        => "default {\n"
           + "    state_entry() {\n"
           + "        string a = iwGetAgentData(\"" + ServiceFirst + "\", DATA_NAME);\n"
           + "        llSay(0, \"T1 [\" + a + \"]\");\n"
           + "        string b = iwGetAgentData(\"" + ServiceSecond + "\", DATA_NAME);\n"
           + "        llSay(0, \"T2 [\" + b + \"]\");\n"
           + "        llSay(0, \"done\");\n"
           + "    }\n"
           + "}\n";

    private static string AsyncScript(int i)
        => "key gQuery = NULL_KEY;\n"
           + "default {\n"
           + "    state_entry() {\n"
           + "        gQuery = llRequestUsername(\"" + ServiceLane[i] + "\");\n"
           + "        if (gQuery != NULL_KEY) llSay(0, \"ask " + i + " key\");\n"
           + "        else llSay(0, \"ask " + i + " null\");\n"
           + "    }\n"
           + "    dataserver(key query_id, string data) {\n"
           + "        if (query_id == gQuery) llSay(0, \"ds " + i + " \" + data);\n"
           + "    }\n"
           + "}\n";

    private static (string Name, string Source)[] ServiceScriptList()
    {
        var list = new List<(string Name, string Source)>
        {
            ("parked", ParkedScript()),
            ("deadline-first", DeadlineFirstScript()),
        };
        for (int i = 0; i < ServiceLane.Length; i++)
            list.Add(("async-" + i, AsyncScript(i)));
        return list.ToArray();
    }

    /// <summary>service.lsl: the service scripts, each behind a "// == &lt;name> ==" marker line.</summary>
    private static string ServiceLsl()
    {
        var sb = new StringBuilder();
        foreach (var (name, source) in ServiceScriptList())
        {
            Line(sb, "// == " + name + " ==");
            sb.Append(source);
        }
        return sb.ToString();
    }

    /// <summary>
    /// The lane's code defaults as the first harness read them: the deferral mode, the thread cap and
    /// the call timeout. The row's mode is the code default `auto`; the file carries what the engine
    /// reported, not what the plan says.
    /// </summary>
    private sealed record LaneDefaults(string Mode, int Threads, int TimeoutMs);

    /// <summary>
    /// P4.19n's recording. The engine clock is the pin's test seam (Clock.SetSourceForTesting), frozen
    /// and moved by hand as the reset run's is, so every call deadline is exact. The deferral mode is
    /// the code default `auto` (PhloxEngine.cs 328: the shipped ini leaves the line commented,
    /// RegionServerDefaults.ini 2590). The calls are held at gates the run controls, through a stub in
    /// front of the test scene's user-account service - the pin's own test seam (ServiceCallDeferralTests
    /// .ServiceGate and InstallAccountDelay, MPL-2.0, not copied) - so the values the scripts receive
    /// are the real ones and only the latency is injected. Three runs, four sections: the parked call
    /// and the single delivery when the worker and the deadline both finish (one harness), the
    /// FailureValue when the deadline wins and the late answer dropped (a second), and the async
    /// lane's cap of 6 in flight, MAX_ASYNC_WORKERS (a third). Each section asserts the behavior the
    /// row names before it records what the engine did.
    /// </summary>
    private static string RunServiceCall(string revision, bool yengine)
    {
        // Before anything is held: the verdict on a gate that never drained is proved to fire here,
        // not only when a run has already gone wrong.
        RequireDrainVerdictFires();
        bool frozen = true;
        ulong now = (ulong)Environment.TickCount64;
        InWorldz.Phlox.Util.Clock.SetSourceForTesting(() => frozen ? now : (ulong)Environment.TickCount64);
        try
        {
            // Every gate the run opens is watched here, so a drain that gave up with a call still
            // held fails the run instead of only reporting on stderr. The drain is asked after every
            // section and not only after the last: each section's gates are disposed when its method
            // returns, so a section whose bounded teardown drain gave up would otherwise leave its
            // gated call running while its own harness disposes the scene and while the sections
            // after it are built and run, and the run would fail only at the end. Asking after each
            // section stops it before the next harness is built.
            var drains = new GateDrain();
            (Section Parked, Section WorkerFirst, LaneDefaults Knobs) delivery =
                RunParkedAndDelivery(yengine, ref now, drains);
            drains.RequireDrained();
            Section deadlineFirst = RunDeadlineFirst(yengine, ref now, drains);
            drains.RequireDrained();
            Section asyncCap = RunAsyncCap(yengine, ref now, drains);
            drains.RequireDrained();
            Section[] sections = { delivery.Parked, delivery.WorkerFirst, deadlineFirst, asyncCap };
            string engine = sections[0].Engine;
            foreach (Section section in sections)
                Require(section.Engine == engine, "the service sections ran on different engines");
            Require(engine == "InWorldz.Phlox", "the service run engine is " + engine);

            var sb = new StringBuilder();
            Line(sb, "pin " + revision);
            Line(sb, "engine " + engine);
            Line(sb, "mode " + delivery.Knobs.Mode);
            Line(sb, "threads " + delivery.Knobs.Threads);
            Line(sb, "timeout " + delivery.Knobs.TimeoutMs);
            foreach (var (name, source) in ServiceScriptList())
                Line(sb, "script " + name + " " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(source))));
            foreach (Section section in sections) sb.Append(section.Body);
            // A backstop for the per-section asks above: every gate the three sections opened is
            // disposed when its method returns and has been asked about by its section's own check,
            // but a future section that opens a gate without one is still caught here rather than
            // committing a recording written with a call still in flight - one that would describe
            // a scene the engine was still answering, which generate and verify would both commit.
            drains.RequireDrained();
            return sb.ToString();
        }
        finally
        {
            InWorldz.Phlox.Util.Clock.SetSourceForTesting(null);
        }
    }

    /// <summary>
    /// Proves the gate drain's verdict fires, because no passing run can: a run whose calls all
    /// drain never reaches the cap, so the only thing that would catch a mistake in the verdict -
    /// a flag never set, a bound never read, a throw that does not happen - is this. A gate is held
    /// the way a stuck call holds it, its drain is given no time to wait, and the run's verdict on
    /// it is required to fail. It runs at the top of every service run, so `generate` and `verify`
    /// both prove it before they record or compare anything.
    /// </summary>
    private static void RequireDrainVerdictFires()
    {
        var drains = new GateDrain();
        var gate = new Gate(drains, TimeSpan.Zero);
        gate.Enter();
        gate.Dispose();
        Require(gate.DrainTimedOut, "a gate held past its drain cap did not record the expiry");
        Require(gate.DrainStuck == 1, "the gate recorded " + gate.DrainStuck + " stuck call(s), not one");
        bool threw = false;
        try
        {
            drains.RequireDrained();
        }
        catch (InvalidOperationException)
        {
            threw = true;
        }

        Require(threw, "the drain verdict did not fail the run on a gate that never drained");
    }

    /// <summary>
    /// One parked call and the single delivery when the worker and the deadline both finish. The
    /// call is held at the gate: the script parks in Syscall (SyscallShim.Defer 1125-1150), the lane
    /// holds the call with its deadline (PhloxExecutionScheduler.DeferServiceCall 1122-1129) and a
    /// service thread runs it. The gate opens before the deadline: the worker answers once and the
    /// script resumes with the name (ProcessSyscallReturns 3033-3080). The clock then moves past the
    /// call's deadline: the sweep finds the call finished and drops it without delivering again -
    /// both finish, and the script still gets exactly one delivery (ProcessServiceDeadlines 1199-1216).
    /// The zero this section records is only a measurement because the deadline-first section reads
    /// the same counter around a sweep that does post, and records a nonzero count there.
    /// </summary>
    private static (Section Parked, Section WorkerFirst, LaneDefaults Knobs) RunParkedAndDelivery(
        bool yengine, ref ulong now, GateDrain drains)
    {
        using var h = ServiceHarness(yengine);
        var exe = ExeScheduler(h);
        RequireAuto(h);
        var knobs = new LaneDefaults(
            h.Engine.ServiceCallDeferral.ToString().ToLowerInvariant(),
            exe.ServiceCallThreads, exe.ServiceCallTimeoutMs);

        using var gate = new Gate(drains);
        UserAccountHelpers.CreateUserWithInventory(h.Scene, "First", "User", ServiceFirst, "pw");
        InstallAccountGate(h, id => id == ServiceFirst ? gate : null);

        UUID item = h.RezScript(ParkedScript());
        if (!h.PumpUntil(() => gate.Entered > 0, Cap))
            throw new InvalidOperationException("the parked call never reached the service: " + h.Diagnose(item));

        // The call is parked: the script is in Syscall, the lane holds one call with its deadline
        // still ahead, one service thread runs it, and the gate holds it.
        Require(h.RunStateOf(item) == "Syscall", "the parked script is " + h.RunStateOf(item));
        List<DeferredServiceCall> outstanding = OutstandingServiceCalls(exe);
        Require(outstanding.Count == 1, "the lane holds " + outstanding.Count + " calls, not one");
        Require(outstanding[0].FunctionName == "iwGetAgentData", "the parked call is " + outstanding[0].FunctionName);
        ulong delta = outstanding[0].Deadline - InWorldz.Phlox.Util.Clock.Now;
        Require(delta == (ulong)exe.ServiceCallTimeoutMs,
            "the parked call's deadline is " + delta + " ms out, not " + exe.ServiceCallTimeoutMs);
        Require(exe.ServiceThreadCount == 1, "the lane has " + exe.ServiceThreadCount + " threads, not one");
        Require(gate.Entered == 1, gate.Entered + " calls reached the gate, not one");

        var parkedBody = new StringBuilder();
        Line(parkedBody, "section parked");
        Line(parkedBody, "call " + outstanding[0].FunctionName);
        Line(parkedBody, "runstate Syscall");
        Line(parkedBody, "outstanding " + outstanding.Count);
        Line(parkedBody, "deadline-delta " + delta);
        Line(parkedBody, "service-threads " + exe.ServiceThreadCount);
        Line(parkedBody, "entered " + gate.Entered);
        foreach (string s in ScriptLines(h)) Line(parkedBody, "said " + s);

        // The gate opens before the deadline: the worker answers once, and the script resumes with
        // the name the real service gave.
        gate.Open();
        if (!h.PumpUntil(() => h.RunStateOf(item) == "Waiting" && CountSaid(h, "done") == 1, Cap))
            throw new InvalidOperationException("the parked call never delivered: " + h.Diagnose(item));
        Require(ScriptLines(h).SequenceEqual(new[] { "ask", "got [First User]", "done" }),
            "the worker-first run said [" + string.Join(",", ScriptLines(h)) + "]");

        // Both finish: the clock moves past the call's deadline. The sweep finds the call finished
        // and drops it without delivering again - one delivery, not two. The transcript alone cannot
        // show a return the sweep posted for the finished call: the script is no longer parked, so
        // the sequence guard would drop it and no say changes. The sweep therefore runs on its own
        // here and the scheduler's return queue is read around it, before any drain can take a
        // posted return away: a deadline pass that posted again leaves its return there. The window
        // that proves no second delivery then is a fixed window: a window that proves something did
        // NOT happen.
        //
        // A window that proves nothing on its own: `posted` is 0 here because the Require below
        // forces it, so the recorded `sweep returns 0` would be a constant that a queue read at the
        // wrong field, a lock that does not synchronize with the pin's enqueue, or a queue drained
        // between the two reads would all still satisfy. The deadline-first section therefore reads
        // this same counter around a sweep that does post - the pin answers a call past its
        // deadline by enqueuing its failure value (PhloxExecutionScheduler.cs 1212) - and records a
        // nonzero count there, so the zero below is measured against a counter this run has shown
        // to be live.
        now += (ulong)exe.ServiceCallTimeoutMs;
        int returnsBefore = SyscallReturnQueueCount(exe);
        RunDeadlineSweep(exe);
        int posted = SyscallReturnQueueCount(exe) - returnsBefore;
        Require(posted == 0, "the deadline pass posted " + posted + " return(s) for the finished call");
        h.PumpExeFor(TimeSpan.FromMilliseconds(300));
        Require(OutstandingServiceCalls(exe).Count == 0, "the finished call survived the deadline pass");
        Require(ScriptLines(h).SequenceEqual(new[] { "ask", "got [First User]", "done" }),
            "the deadline pass delivered a second time: [" + string.Join(",", ScriptLines(h)) + "]");
        Require(h.RunStateOf(item) == "Waiting", "the script is " + h.RunStateOf(item) + " after the deadline pass");

        var workerBody = new StringBuilder();
        Line(workerBody, "section worker-first");
        foreach (string s in ScriptLines(h)) Line(workerBody, "said " + s);
        Line(workerBody, "deliveries " + CountSaid(h, "got [First User]"));
        Line(workerBody, "runstate Waiting");
        Line(workerBody, "sweep returns " + posted);
        Line(workerBody, "outstanding after deadline 0");
        Line(workerBody, "deliveries after deadline " + CountSaid(h, "got [First User]"));
        return (new Section(h.Engine.Name, parkedBody.ToString()),
            new Section(h.Engine.Name, workerBody.ToString()), knobs);
    }

    /// <summary>
    /// The FailureValue when the deadline wins, and the late answer dropped. The first call is held
    /// past its deadline: the sweep answers the script with the function's failure value
    /// (ProcessServiceDeadlines 1199-1216 posts the FailureValue at 1212) and the script parks in
    /// its second call. The sweep runs on its own here and the scheduler's return queue is read
    /// around it, so the recording carries the count of returns the deadline pass posted - a
    /// nonzero one, which is what shows the counter the worker-first section's `sweep returns 0`
    /// is measured against is live. The first answer then arrives while the script waits on the
    /// second; its sequence number no longer matches and the lane drops it (RunServiceCall
    /// 1176-1196, ProcessSyscallReturns 3048-3050), so the second call still gets its own name and
    /// the late answer never lands in a later syscall.
    /// </summary>
    private static Section RunDeadlineFirst(bool yengine, ref ulong now, GateDrain drains)
    {
        using var h = ServiceHarness(yengine);
        var exe = ExeScheduler(h);
        RequireAuto(h);

        using var firstGate = new Gate(drains);
        using var secondGate = new Gate(drains);
        UserAccountHelpers.CreateUserWithInventory(h.Scene, "First", "User", ServiceFirst, "pw");
        UserAccountHelpers.CreateUserWithInventory(h.Scene, "Second", "User", ServiceSecond, "pw");
        InstallAccountGate(h, id => id == ServiceFirst ? firstGate : id == ServiceSecond ? secondGate : null);

        UUID item = h.RezScript(DeadlineFirstScript());
        if (!h.PumpUntil(() => firstGate.Entered > 0, Cap))
            throw new InvalidOperationException("the first call never reached the service: " + h.Diagnose(item));
        Require(h.RunStateOf(item) == "Syscall", "the first call's script is " + h.RunStateOf(item));

        // The deadline passes while the gate holds the call: the script resumes with the failure
        // value ("", the iwGetAgentData failure value at SyscallShim.cs 5846) and parks in its
        // second call.
        //
        // The sweep runs on its own here, as the worker-first section's does, so the return queue
        // can be read around it before the pump's ProcessSyscallReturns takes the posted return
        // away (PhloxExecutionScheduler.cs 1366-1367 runs the sweep and then the drain). The pin
        // answers a call past its deadline by enqueuing that call's failure value (1212), so the
        // count is one, and it is the count that shows the queue is where the sweep posts and that
        // nothing drains it between the two reads: without it the worker-first `sweep returns 0`
        // would be a zero this run never demonstrated the counter could be other than.
        now += (ulong)exe.ServiceCallTimeoutMs;
        int returnsBefore = SyscallReturnQueueCount(exe);
        RunDeadlineSweep(exe);
        int deadlinePosted = SyscallReturnQueueCount(exe) - returnsBefore;
        Require(deadlinePosted == 1,
            "the deadline pass posted " + deadlinePosted + " return(s) for the expired call, not its one failure value");
        if (!h.PumpUntil(() => CountSaid(h, "T1 []") == 1 && secondGate.Entered > 0, Cap))
            throw new InvalidOperationException("the deadline never answered the call: " + h.Diagnose(item));
        Require(h.RunStateOf(item) == "Syscall",
            "the script is " + h.RunStateOf(item) + " parked in its second call");
        Require(firstGate.Inside == 1, "the first call left the gate before the run opened it");

        // The late answer now arrives while the script waits on its second call. The run waits for
        // its thread to be idle again - a thread is idle only after its call's answer was handled -
        // and then requires the script still parked and the transcript one line long: the late
        // answer was dropped, not delivered and not leaked into the second call.
        firstGate.Open();
        if (!h.PumpUntil(() => firstGate.Inside == 0 && IdleServiceThreads(h) > 0, Cap))
            throw new InvalidOperationException("the late answer was never handled");
        h.PumpExeFor(TimeSpan.FromMilliseconds(300));
        Require(h.RunStateOf(item) == "Syscall", "the late answer resumed the script");
        Require(ScriptLines(h).SequenceEqual(new[] { "T1 []" }),
            "the late answer landed: [" + string.Join(",", ScriptLines(h)) + "]");
        string runstateWhenLate = h.RunStateOf(item);

        secondGate.Open();
        if (!h.PumpUntil(() => CountSaid(h, "done") == 1 && h.RunStateOf(item) == "Waiting", Cap))
            throw new InvalidOperationException("the second call never delivered: " + h.Diagnose(item));
        Require(ScriptLines(h).SequenceEqual(new[] { "T1 []", "T2 [Second User]", "done" }),
            "the deadline-first run said [" + string.Join(",", ScriptLines(h)) + "]");

        var sb = new StringBuilder();
        Line(sb, "section deadline-first");
        foreach (string s in ScriptLines(h)) Line(sb, "said " + s);
        // The same observation the worker-first section records as 0: the returns the deadline pass
        // posted into the scheduler's queue, read around a sweep run on its own. Here it is 1 - the
        // pin's failure value - so the two sections together show the counter can be nonzero and
        // that this one is the queue the sweep posts into.
        Line(sb, "sweep returns " + deadlinePosted);
        Line(sb, "late-handled yes");
        Line(sb, "runstate when late " + runstateWhenLate);
        Line(sb, "answers " + ScriptLines(h).Count(s => s.StartsWith("T")));
        return new Section(h.Engine.Name, sb.ToString());
    }

    /// <summary>
    /// The async lane's cap of 6 in flight, MAX_ASYNC_WORKERS (PhloxExecutionScheduler.cs 209,
    /// PerformAsyncCall/EnsureAsyncWorker/DrainAsyncQueue 3480-3514). Eight llRequestUsername calls -
    /// each a long-running syscall RunAsync hands to the lane - are posted by eight scripts, each
    /// parked in its own call. The lane starts at most 6 workers and queues the other 2; the gate
    /// holds all 8 bodies, so the cap is seen while the calls are outstanding, whatever the machine's
    /// speed. The gate then opens: every queued call runs, every script answers with its own user's
    /// name, and the workers drain.
    /// </summary>
    private static Section RunAsyncCap(bool yengine, ref ulong now, GateDrain drains)
    {
        using var h = ServiceHarness(yengine);
        var exe = ExeScheduler(h);
        RequireAuto(h);

        using var gate = new Gate(drains);
        InstallAccountGate(h, id => Array.IndexOf(ServiceLane, id) >= 0 ? gate : null);
        var items = new UUID[ServiceLane.Length];
        for (int i = 0; i < ServiceLane.Length; i++)
        {
            UserAccountHelpers.CreateUserWithInventory(h.Scene, "Lane", "User" + i, ServiceLane[i], "pw");
            items[i] = h.RezScript(AsyncScript(i));
        }

        // The lane saturates: 6 workers, each holding one call at the gate, 2 calls queued, all 8
        // scripts parked. The 6 and the 2 are the pin's cap (MAX_ASYNC_WORKERS) and the overflow it
        // leaves; a different cap fails here instead of recording a new number quietly.
        if (!h.PumpUntil(() => items.All(it => h.RunStateOf(it) == "Syscall")
                && AsyncWorkerCount(exe) == 6
                && AsyncQueueCount(exe) == 2
                && gate.Entered == 6, Cap))
            throw new InvalidOperationException(
                "the async lane never saturated at its cap: workers " + AsyncWorkerCount(exe)
                + ", queued " + AsyncQueueCount(exe) + ", entered " + gate.Entered);

        var sb = new StringBuilder();
        Line(sb, "section async-cap");
        Line(sb, "workers " + AsyncWorkerCount(exe));
        Line(sb, "queued " + AsyncQueueCount(exe));
        Line(sb, "parked " + items.Length);
        Line(sb, "entered " + gate.Entered);

        gate.Open();
        if (!h.PumpUntil(() => items.All(it => h.RunStateOf(it) == "Sleeping"), Cap))
            throw new InvalidOperationException("the async calls never all answered: " + Describe(items, h));
        // Every return carries the body's 100 ms delay (LSLSystemAPI.llRequestUsername's SysReturn);
        // the frozen clock moves by exactly that much, once, for all eight.
        now += 100;
        for (int i = 0; i < items.Length; i++)
        {
            int index = i;
            if (!h.PumpUntil(() => CountSaid(h, "ask " + index + " key") == 1
                    && CountSaid(h, "ds " + index + " Lane User" + index) == 1, Cap))
                throw new InvalidOperationException(
                    "call " + index + " never answered with its own name: [" + string.Join(",", ScriptLines(h)) + "]");
        }
        if (!h.PumpUntil(() => AsyncWorkerCount(exe) == 0 && AsyncQueueCount(exe) == 0, Cap))
            throw new InvalidOperationException("the async workers never drained");
        for (int i = 0; i < items.Length; i++)
            Line(sb, "ask " + i + " key");
        for (int i = 0; i < items.Length; i++)
            Line(sb, "ds " + i + " Lane User" + i);
        Line(sb, "workers after " + AsyncWorkerCount(exe));
        Line(sb, "queued after " + AsyncQueueCount(exe));
        return new Section(h.Engine.Name, sb.ToString());
    }

    private static string Describe(UUID[] items, SchedulerHarness h)
        => string.Join(",", items.Select(it => h.RunStateOf(it))) + " said [" + string.Join(",", ScriptLines(h)) + "]";

    /// <summary>
    /// A harness for the service run: the chat throttle off, as the reset run's, so no frozen-clock
    /// rate window can refuse a recorded line.
    /// </summary>
    private static SchedulerHarness ServiceHarness(bool yengine)
    {
        var h = new SchedulerHarness(
            cfg => cfg.Configs["InWorldz.Phlox"].Set("ChatThrottle", "false"), withYEngine: yengine);
        RequireEngines(h, yengine);
        return h;
    }

    private static void RequireAuto(SchedulerHarness h)
        => Require(h.Engine.ServiceCallDeferral == ServiceCallDeferralMode.Auto,
            "the deferral mode is " + h.Engine.ServiceCallDeferral + ", not the code default auto");

    private static List<DeferredServiceCall> OutstandingServiceCalls(PhloxExecutionScheduler exe)
        => (List<DeferredServiceCall>)PrivateField(exe, "m_OutstandingServiceCalls")!;

    /// <summary>The scheduler's queue of posted syscall returns (PhloxExecutionScheduler
    /// m_SyscallReturns), read under the pin's own lock.</summary>
    private static int SyscallReturnQueueCount(PhloxExecutionScheduler exe)
    {
        object returns = PrivateField(exe, "m_SyscallReturns")!;
        lock (returns) return ((System.Collections.ICollection)returns).Count;
    }

    /// <summary>
    /// Runs the pin's deadline sweep on its own (PhloxExecutionScheduler.ProcessServiceDeadlines,
    /// private), so the caller can read the return queue around it before DoWork's drain takes a
    /// posted return away.
    /// </summary>
    private static void RunDeadlineSweep(PhloxExecutionScheduler exe)
    {
        MethodInfo sweep = exe.GetType().GetMethod("ProcessServiceDeadlines",
            BindingFlags.Instance | BindingFlags.NonPublic)
            ?? throw new InvalidOperationException("the pin's scheduler has no ProcessServiceDeadlines");
        sweep.Invoke(exe, null);
    }

    private static int AsyncWorkerCount(PhloxExecutionScheduler exe)
        => (int)PrivateField(exe, "m_AsyncWorkers")!;

    private static int AsyncQueueCount(PhloxExecutionScheduler exe)
        => ((System.Collections.Concurrent.ConcurrentQueue<SyscallShim.LongRunSyscallDelegate>)
            PrivateField(exe, "m_AsyncQueue")!).Count;

    /// <summary>Service threads waiting for work: a thread is idle again only after its call's
    /// answer was handled.</summary>
    private static int IdleServiceThreads(SchedulerHarness h)
        => (int)PrivateField(ExeScheduler(h), "m_ServiceThreadsIdle")!;

    private static object PrivateField(object target, string name)
    {
        for (Type cursor = target.GetType(); cursor != null; cursor = cursor.BaseType)
        {
            FieldInfo field = cursor.GetField(name, BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic);
            if (field != null) return field.GetValue(target)!;
        }
        throw new InvalidOperationException(name + " was not found");
    }

    /// <summary>
    /// Puts a gating stub in front of the test scene's user-account service: the real service runs
    /// behind it, so the values the scripts receive are real and only the latency is injected. A
    /// GetUserAccount whose id maps to a gate is held at that gate until the run opens it; a lookup
    /// the account cache can answer is never held, as the remote connector's is not. The seam follows
    /// the pin's own tests (Tests/InWorldz.Phlox.Tests/ServiceCallDeferralTests.cs,
    /// InstallAccountDelay and InstallAccountGate, MPL-2.0, not copied).
    /// </summary>
    private static void InstallAccountGate(SchedulerHarness h, Func<UUID, Gate> gateForId)
    {
        var inner = h.Scene.UserAccountService;
        var cache = h.Scene.RequestModuleInterface<IUserAccountCacheModule>();
        var proxy = GateProxy<IUserAccountService>.Wrap(inner, (m, a) =>
        {
            if (m.Name != nameof(IUserAccountService.GetUserAccount)) return null;
            if (a.Length != 2 || a[1] is not UUID id) return null;
            bool cached = false;
            if (cache != null) cache.Get(id, out cached);
            return cached ? null : gateForId(id);
        });
        typeof(Scene).GetField("m_UserAccountService", BindingFlags.NonPublic | BindingFlags.Instance)!
            .SetValue(h.Scene, proxy);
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

    // ── The timers (P4.19b) ───────────────────────────────────────────────────

    /// <summary>
    /// P4.19b's recording: Phlox's timer rules on a hand-driven engine clock. The
    /// clamp lives at the API entry (LSLSystemAPI.llSetTimerEvent): a positive
    /// request below the region's floor is raised to it, while zero and negative
    /// are left exactly as they were, and the scheduler arms a timer only for an
    /// interval above zero (PhloxExecutionScheduler.SetTimer, which also removes
    /// the handle and any timer event already queued). A timer whose wake passes
    /// while the script sleeps loses its handle (CheckSleepingScripts) and its
    /// event waits on the script's queue - the one queued timer - and a re-arm
    /// replaces it; the next arm is made when the event is delivered
    /// (StartEvent's CheckAndResetTimer), not when it fires. The engine clock is
    /// the pin's test seam, frozen and moved by hand as the reset run moves it, so
    /// every wake is exact, and the chat throttle is off for the frozen clock's
    /// sake, as the reset run turns it off. Each section asserts the row's fact
    /// before it records what the engine did. The floor, the interval, the armed
    /// wake, the queued event and the timer handles are read from the engine's own
    /// state (PhloxEngine.MinTimerInterval, RuntimeState.TimerInterval and
    /// TimerLastScheduledOn, the scheduler's own earliest sleep-heap wake,
    /// m_TimerHandles), never written from the recorder's constants.
    /// </summary>
    private static string RunTimers(string revision, bool yengine)
    {
        bool frozen = true;
        ulong now = (ulong)Environment.TickCount64;
        InWorldz.Phlox.Util.Clock.SetSourceForTesting(() => frozen ? now : (ulong)Environment.TickCount64);
        try
        {
            Section[] sections =
            {
                RunFloorSection(yengine, ref now),
                RunStopSection(yengine, ref now),
                RunQueuedSection(yengine, ref now),
                RunReplaceSection(yengine, ref now),
            };
            string engine = sections[0].Engine;
            foreach (Section section in sections)
                RequireTimer(section.Engine == engine, "the timer sections ran on different engines");
            RequireTimer(engine == "InWorldz.Phlox", "the timer run engine is " + engine);

            var sb = new StringBuilder();
            Line(sb, "pin " + revision);
            Line(sb, "engine " + engine);
            Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(TimerScript))));
            foreach (Section section in sections) sb.Append(section.Body);
            return sb.ToString();
        }
        finally
        {
            InWorldz.Phlox.Util.Clock.SetSourceForTesting(null);
        }
    }

    /// <summary>
    /// The floor: a positive request below it becomes the floor, at the API entry.
    /// The recording reads the interval the engine holds, the handle count and the
    /// engine's own next wake, then steps the clock to just before the floor -
    /// where a raw 0.01 request would already have ticked - and to the floor,
    /// where the tick runs and its delivery re-arms the timer at the floor's
    /// interval.
    /// </summary>
    private static Section RunFloorSection(bool yengine, ref ulong now)
    {
        using var h = TimerHarness(yengine);
        UUID item = h.RezScript(TimerScript);
        var tap = new EventTap(h, item);
        var exe = ExeScheduler(h);
        if (!tap.PumpUntil(() => CountSaid(h, "entry") == 1 && h.RunStateOf(item) == "Waiting", Cap))
            throw new InvalidOperationException("the timer script never started: " + h.Diagnose(item));
        ulong t0 = InWorldz.Phlox.Util.Clock.Now;
        float floor = h.Engine.MinTimerInterval;
        RequireTimer(floor == 0.1f, "the engine's timer floor is " + F(floor) + " s, not 0.1");
        RuntimeState state = TimerState(h, item);

        Drive(h, "t:floor");
        if (!tap.PumpUntil(() => CountSaid(h, "floor") == 1, Cap))
            throw new InvalidOperationException("the floor request never ran: " + h.Diagnose(item));
        int armedInterval = state.TimerInterval;
        int armedHandles = TimerHandles(exe);
        ulong? armedWake = NextWakeOffset(exe, t0);
        RequireTimer(armedInterval == 100,
            "the engine holds an interval of " + armedInterval + " ms after the 0.01 request, not 100");
        RequireTimer(armedHandles == 1, "the floor request armed " + armedHandles + " timers, not one");
        RequireTimer(armedWake == 100,
            "the floor request armed its wake " + WakeText(armedWake) + " ms out, not 100");

        now += 90;   // just before the floor: a raw 0.01 request ticked at 10
        tap.PumpFor(TimeSpan.FromMilliseconds(300));
        RequireTimer(CountSaid(h, "tick") == 0, "the below-floor request ticked before the floor");
        RequireTimer(TimerHandles(exe) == 1, "the timer lost its handle before its wake");
        int beforeTicks = CountSaid(h, "tick");
        int beforeHandles = TimerHandles(exe);
        string beforeQueue = QueueText(tap);
        ulong? beforeWake = NextWakeOffset(exe, t0);
        ulong beforeElapsed = ElapsedSince(t0);

        now += 10;   // the floor
        if (!tap.PumpUntil(() => CountSaid(h, "tick") == 1, Cap))
            throw new InvalidOperationException("the floor timer never ticked: " + h.Diagnose(item));
        ulong armedAt = state.TimerLastScheduledOn - t0;
        RequireTimer(armedAt == 100, "the tick's delivery re-armed the timer " + armedAt + " ms out, not 100");
        RequireTimer(TimerHandles(exe) == 1, "the delivered tick did not re-arm the timer");
        int floorTicks = CountSaid(h, "tick");
        int floorHandles = TimerHandles(exe);
        string floorQueue = QueueText(tap);
        ulong? floorWake = NextWakeOffset(exe, t0);
        RequireTimer(floorWake == 200, "the re-armed wake is " + WakeText(floorWake) + " ms out, not 200");
        ulong floorElapsed = ElapsedSince(t0);

        var sb = new StringBuilder();
        Line(sb, "section floor");
        Line(sb, "floor " + F(floor));
        Line(sb, "armed interval " + armedInterval + " handles " + armedHandles + " wake " + WakeText(armedWake));
        Line(sb, "step " + beforeElapsed + " ticks " + beforeTicks + " handles " + beforeHandles + " queue " + beforeQueue
             + " wake " + WakeText(beforeWake));
        Line(sb, "step " + floorElapsed + " ticks " + floorTicks + " handles " + floorHandles + " queue " + floorQueue
             + " wake " + WakeText(floorWake) + " armed-at " + armedAt);
        AppendTrace(sb, h, tap, item);
        return new Section(h.Engine.Name, sb.ToString());
    }

    /// <summary>
    /// Zero and negative stop the timer and are not raised: llSetTimerEvent leaves
    /// them exactly as they were and SetTimer arms only an interval above zero.
    /// The read-back interval is the evidence - zero holds 0 and the negative
    /// holds its raw -1000 ms, where an engine that raised either would hold the
    /// floor and tick. Between the two stops the timer is armed again, so the
    /// second stop stops a live timer, not a stopped one.
    /// </summary>
    private static Section RunStopSection(bool yengine, ref ulong now)
    {
        using var h = TimerHarness(yengine);
        UUID item = h.RezScript(TimerScript);
        var tap = new EventTap(h, item);
        var exe = ExeScheduler(h);
        if (!tap.PumpUntil(() => CountSaid(h, "entry") == 1 && h.RunStateOf(item) == "Waiting", Cap))
            throw new InvalidOperationException("the timer script never started: " + h.Diagnose(item));
        ulong t0 = InWorldz.Phlox.Util.Clock.Now;
        RuntimeState state = TimerState(h, item);

        Drive(h, "t:half");
        if (!tap.PumpUntil(() => CountSaid(h, "half") == 1, Cap))
            throw new InvalidOperationException("the first arm never ran: " + h.Diagnose(item));
        int firstInterval = state.TimerInterval;
        int firstHandles = TimerHandles(exe);
        ulong? firstWake = NextWakeOffset(exe, t0);
        RequireTimer(firstInterval == 500, "the engine holds an interval of " + firstInterval + " ms, not 500");
        RequireTimer(firstHandles == 1, "the arm armed " + firstHandles + " timers, not one");
        RequireTimer(firstWake == 500, "the armed wake is " + WakeText(firstWake) + " ms out, not 500");

        Drive(h, "t:zero");
        if (!tap.PumpUntil(() => CountSaid(h, "zero") == 1, Cap))
            throw new InvalidOperationException("the zero request never ran: " + h.Diagnose(item));
        int zeroInterval = state.TimerInterval;
        int zeroHandles = TimerHandles(exe);
        ulong? zeroWake = NextWakeOffset(exe, t0);
        RequireTimer(zeroInterval == 0, "zero did not stop the timer: the engine holds " + zeroInterval + " ms");
        RequireTimer(zeroHandles == 0, "zero left " + zeroHandles + " timer handles");
        RequireTimer(zeroWake == null, "zero left a wake armed: " + WakeText(zeroWake));

        now += 1000;   // twice the stopped interval
        tap.PumpFor(TimeSpan.FromMilliseconds(300));
        RequireTimer(CountSaid(h, "tick") == 0, "the stopped timer ticked");
        RequireTimer(TimerHandles(exe) == 0, "the stopped timer re-armed itself");
        int zeroStepTicks = CountSaid(h, "tick");
        int zeroStepHandles = TimerHandles(exe);
        string zeroStepQueue = QueueText(tap);
        ulong? zeroStepWake = NextWakeOffset(exe, t0);
        ulong zeroStepElapsed = ElapsedSince(t0);

        Drive(h, "t:half");
        if (!tap.PumpUntil(() => CountSaid(h, "half") == 2, Cap))
            throw new InvalidOperationException("the re-arm never ran: " + h.Diagnose(item));
        int secondInterval = state.TimerInterval;
        int secondHandles = TimerHandles(exe);
        ulong? secondWake = NextWakeOffset(exe, t0);
        RequireTimer(secondInterval == 500, "the engine holds an interval of " + secondInterval + " ms, not 500");
        RequireTimer(secondHandles == 1, "the re-arm armed " + secondHandles + " timers, not one");
        RequireTimer(secondWake == 1500, "the re-armed wake is " + WakeText(secondWake) + " ms out, not 1500");

        Drive(h, "t:neg");
        if (!tap.PumpUntil(() => CountSaid(h, "neg") == 1, Cap))
            throw new InvalidOperationException("the negative request never ran: " + h.Diagnose(item));
        int negInterval = state.TimerInterval;
        int negHandles = TimerHandles(exe);
        ulong? negWake = NextWakeOffset(exe, t0);
        RequireTimer(negInterval == -1000,
            "the negative request was raised: the engine holds " + negInterval + " ms, not -1000");
        RequireTimer(negHandles == 0, "the negative request left " + negHandles + " timer handles");
        RequireTimer(negWake == null, "the negative request left a wake armed: " + WakeText(negWake));

        now += 1000;  // past the wakes a raised floor (1100) or the ignored live timer (1500) would have armed
        tap.PumpFor(TimeSpan.FromMilliseconds(300));
        RequireTimer(CountSaid(h, "tick") == 0, "the stopped timer ticked after the negative request");
        RequireTimer(TimerHandles(exe) == 0, "the stopped timer re-armed itself after the negative request");
        int negStepTicks = CountSaid(h, "tick");
        int negStepHandles = TimerHandles(exe);
        string negStepQueue = QueueText(tap);
        ulong? negStepWake = NextWakeOffset(exe, t0);
        ulong negStepElapsed = ElapsedSince(t0);

        var sb = new StringBuilder();
        Line(sb, "section stop");
        Line(sb, "armed interval " + firstInterval + " handles " + firstHandles + " wake " + WakeText(firstWake));
        Line(sb, "stopped interval " + zeroInterval + " handles " + zeroHandles + " wake " + WakeText(zeroWake));
        Line(sb, "step " + zeroStepElapsed + " ticks " + zeroStepTicks + " handles " + zeroStepHandles + " queue " + zeroStepQueue
             + " wake " + WakeText(zeroStepWake));
        Line(sb, "armed interval " + secondInterval + " handles " + secondHandles + " wake " + WakeText(secondWake));
        Line(sb, "stopped interval " + negInterval + " handles " + negHandles + " wake " + WakeText(negWake));
        Line(sb, "step " + negStepElapsed + " ticks " + negStepTicks + " handles " + negStepHandles + " queue " + negStepQueue
             + " wake " + WakeText(negStepWake));
        AppendTrace(sb, h, tap, item);
        return new Section(h.Engine.Name, sb.ToString());
    }

    /// <summary>
    /// The one queued timer and the next arm at delivery: a timer whose wake passes
    /// while the script sleeps loses its handle and its event waits on the script's
    /// queue - the one queued timer, and no second one fires while it waits,
    /// because the handle is gone. The sleep's end delivers it, and the delivery
    /// re-arms the timer at the delivery's clock reading: the next wake is the
    /// delivery plus the interval, proven by a step one millisecond before it that
    /// ticks nothing and a step at it that ticks again.
    /// </summary>
    private static Section RunQueuedSection(bool yengine, ref ulong now)
    {
        using var h = TimerHarness(yengine);
        UUID item = h.RezScript(TimerScript);
        var tap = new EventTap(h, item);
        var exe = ExeScheduler(h);
        if (!tap.PumpUntil(() => CountSaid(h, "entry") == 1 && h.RunStateOf(item) == "Waiting", Cap))
            throw new InvalidOperationException("the timer script never started: " + h.Diagnose(item));
        ulong t0 = InWorldz.Phlox.Util.Clock.Now;
        RuntimeState state = TimerState(h, item);

        Drive(h, "t:ten");
        if (!tap.PumpUntil(() => CountSaid(h, "ten") == 1, Cap))
            throw new InvalidOperationException("the arm never ran: " + h.Diagnose(item));
        int armedInterval = state.TimerInterval;
        int armedHandles = TimerHandles(exe);
        ulong? armedWake = NextWakeOffset(exe, t0);
        RequireTimer(armedInterval == 100, "the engine holds an interval of " + armedInterval + " ms, not 100");
        RequireTimer(armedHandles == 1, "the arm armed " + armedHandles + " timers, not one");
        RequireTimer(armedWake == 100, "the armed wake is " + WakeText(armedWake) + " ms out, not 100");

        Drive(h, "t:busy");
        if (!tap.PumpUntil(() => h.RunStateOf(item) == "Sleeping", Cap))
            throw new InvalidOperationException("the busy handler never slept: " + h.Diagnose(item));

        now += 100;   // the armed wake, inside the sleep
        if (!tap.PumpUntil(() => tap.Queue().Count == 1, Cap))
            throw new InvalidOperationException("the fired timer never queued: " + h.Diagnose(item));
        RequireTimer(QueueText(tap) == "1 TIMER", "the fired timer is not the one queued event: " + QueueText(tap));
        RequireTimer(TimerHandles(exe) == 0, "the fired timer kept its handle");
        RequireTimer(CountSaid(h, "tick") == 0, "the fired timer ran before its delivery");
        int fireTicks = CountSaid(h, "tick");
        int fireHandles = TimerHandles(exe);
        string fireQueue = QueueText(tap);
        ulong? fireWake = NextWakeOffset(exe, t0);
        ulong fireElapsed = ElapsedSince(t0);

        now += 100;   // fire plus the interval: no second fire, the handle is gone
        tap.PumpFor(TimeSpan.FromMilliseconds(300));
        RequireTimer(CountSaid(h, "tick") == 0, "the timer fired a second time before its delivery");
        RequireTimer(TimerHandles(exe) == 0, "the fired timer re-armed before its delivery");
        RequireTimer(tap.Queue().Count == 1, "the queued timer left the queue before its delivery");
        int secondTicks = CountSaid(h, "tick");
        int secondHandles = TimerHandles(exe);
        string secondQueue = QueueText(tap);
        ulong? secondWake = NextWakeOffset(exe, t0);
        ulong secondElapsed = ElapsedSince(t0);

        now += 4800;   // the sleep's end
        if (!tap.PumpUntil(() => CountSaid(h, "tick") == 1, Cap))
            throw new InvalidOperationException("the queued timer never ran at the sleep's end: " + h.Diagnose(item));
        ulong armedAt = state.TimerLastScheduledOn - t0;
        RequireTimer(armedAt == 5000,
            "the re-arm is " + armedAt + " ms out, not the delivery at 5000: the next arm is not at the delivery");
        RequireTimer(TimerHandles(exe) == 1, "the delivery did not re-arm the timer");
        int deliverTicks = CountSaid(h, "tick");
        int deliverHandles = TimerHandles(exe);
        string deliverQueue = QueueText(tap);
        ulong? deliverWake = NextWakeOffset(exe, t0);
        RequireTimer(deliverWake == 5100, "the re-armed wake is " + WakeText(deliverWake) + " ms out, not 5100");
        ulong deliverElapsed = ElapsedSince(t0);

        now += 99;   // the re-armed wake minus one millisecond
        tap.PumpFor(TimeSpan.FromMilliseconds(300));
        RequireTimer(CountSaid(h, "tick") == 1, "the timer ticked before its re-armed wake");
        int beforeTicks = CountSaid(h, "tick");
        int beforeHandles = TimerHandles(exe);
        string beforeQueue = QueueText(tap);
        ulong? beforeWake = NextWakeOffset(exe, t0);
        ulong beforeElapsed = ElapsedSince(t0);

        now += 1;   // the re-armed wake: delivery to delivery
        if (!tap.PumpUntil(() => CountSaid(h, "tick") == 2, Cap))
            throw new InvalidOperationException("the re-armed timer never ticked: " + h.Diagnose(item));
        ulong rearmedAt = state.TimerLastScheduledOn - t0;
        RequireTimer(rearmedAt == 5100, "the second re-arm is " + rearmedAt + " ms out, not 5100");
        int afterTicks = CountSaid(h, "tick");
        int afterHandles = TimerHandles(exe);
        string afterQueue = QueueText(tap);
        ulong? afterWake = NextWakeOffset(exe, t0);
        RequireTimer(afterWake == 5200, "the third wake is " + WakeText(afterWake) + " ms out, not 5200");
        ulong afterElapsed = ElapsedSince(t0);

        var sb = new StringBuilder();
        Line(sb, "section queued");
        Line(sb, "armed interval " + armedInterval + " handles " + armedHandles + " wake " + WakeText(armedWake));
        Line(sb, "step " + fireElapsed + " ticks " + fireTicks + " handles " + fireHandles + " queue " + fireQueue
             + " wake " + WakeText(fireWake));
        Line(sb, "step " + secondElapsed + " ticks " + secondTicks + " handles " + secondHandles + " queue " + secondQueue
             + " wake " + WakeText(secondWake));
        Line(sb, "deliver " + deliverElapsed + " ticks " + deliverTicks + " handles " + deliverHandles + " queue " + deliverQueue
             + " wake " + WakeText(deliverWake) + " armed-at " + armedAt);
        Line(sb, "step " + beforeElapsed + " ticks " + beforeTicks + " handles " + beforeHandles + " queue " + beforeQueue
             + " wake " + WakeText(beforeWake));
        Line(sb, "step " + afterElapsed + " ticks " + afterTicks + " handles " + afterHandles + " queue " + afterQueue
             + " wake " + WakeText(afterWake) + " armed-at " + rearmedAt);
        AppendTrace(sb, h, tap, item);
        return new Section(h.Engine.Name, sb.ToString());
    }

    /// <summary>
    /// The re-arm replaces the queued timer: SetTimer removes the handle and any
    /// timer event already queued before it arms again, so the fired timer that
    /// waits in the queue is dropped when the busy handler's own llSetTimerEvent
    /// replaces it - it never runs - and the new interval arms from the call's
    /// clock reading. The tick that follows is the new timer's, one full interval
    /// after the call, not the replaced one's.
    /// </summary>
    private static Section RunReplaceSection(bool yengine, ref ulong now)
    {
        using var h = TimerHarness(yengine);
        UUID item = h.RezScript(TimerScript);
        var tap = new EventTap(h, item);
        var exe = ExeScheduler(h);
        if (!tap.PumpUntil(() => CountSaid(h, "entry") == 1 && h.RunStateOf(item) == "Waiting", Cap))
            throw new InvalidOperationException("the timer script never started: " + h.Diagnose(item));
        ulong t0 = InWorldz.Phlox.Util.Clock.Now;
        RuntimeState state = TimerState(h, item);

        Drive(h, "t:ten");
        if (!tap.PumpUntil(() => CountSaid(h, "ten") == 1, Cap))
            throw new InvalidOperationException("the arm never ran: " + h.Diagnose(item));
        int armedInterval = state.TimerInterval;
        int armedHandles = TimerHandles(exe);
        ulong? armedWake = NextWakeOffset(exe, t0);
        RequireTimer(armedInterval == 100, "the engine holds an interval of " + armedInterval + " ms, not 100");
        RequireTimer(armedHandles == 1, "the arm armed " + armedHandles + " timers, not one");
        RequireTimer(armedWake == 100, "the armed wake is " + WakeText(armedWake) + " ms out, not 100");

        Drive(h, "t:busy-rearm");
        if (!tap.PumpUntil(() => h.RunStateOf(item) == "Sleeping", Cap))
            throw new InvalidOperationException("the busy handler never slept: " + h.Diagnose(item));

        now += 100;   // the armed wake, inside the sleep
        if (!tap.PumpUntil(() => tap.Queue().Count == 1, Cap))
            throw new InvalidOperationException("the fired timer never queued: " + h.Diagnose(item));
        RequireTimer(QueueText(tap) == "1 TIMER", "the fired timer is not the one queued event: " + QueueText(tap));
        RequireTimer(TimerHandles(exe) == 0, "the fired timer kept its handle");
        RequireTimer(CountSaid(h, "tick") == 0, "the fired timer ran before its delivery");
        int fireTicks = CountSaid(h, "tick");
        int fireHandles = TimerHandles(exe);
        string fireQueue = QueueText(tap);
        ulong? fireWake = NextWakeOffset(exe, t0);
        ulong fireElapsed = ElapsedSince(t0);

        now += 4900;   // the sleep's end: the handler resumes and re-arms itself
        if (!tap.PumpUntil(() => CountSaid(h, "rearmed") == 1, Cap))
            throw new InvalidOperationException("the busy handler never re-armed: " + h.Diagnose(item));
        RequireTimer(CountSaid(h, "tick") == 0, "the replaced timer ran anyway");
        RequireTimer(tap.Queue().Count == 0, "the replaced timer stayed queued: " + QueueText(tap));
        int rearmTicks = CountSaid(h, "tick");
        int rearmHandles = TimerHandles(exe);
        string rearmQueue = QueueText(tap);
        int rearmInterval = state.TimerInterval;
        ulong armedAt = state.TimerLastScheduledOn - t0;
        ulong? rearmWake = NextWakeOffset(exe, t0);
        RequireTimer(rearmInterval == 500, "the re-arm holds an interval of " + rearmInterval + " ms, not 500");
        RequireTimer(rearmHandles == 1, "the re-arm armed " + rearmHandles + " timers, not one");
        RequireTimer(armedAt == 5000, "the re-arm is " + armedAt + " ms out, not the call at 5000");
        RequireTimer(rearmWake == 5500, "the re-armed wake is " + WakeText(rearmWake) + " ms out, not 5500");
        ulong rearmElapsed = ElapsedSince(t0);

        now += 499;   // the new wake minus one millisecond
        tap.PumpFor(TimeSpan.FromMilliseconds(300));
        RequireTimer(CountSaid(h, "tick") == 0, "the new timer ticked before its wake");
        int beforeTicks = CountSaid(h, "tick");
        int beforeHandles = TimerHandles(exe);
        string beforeQueue = QueueText(tap);
        ulong? beforeWake = NextWakeOffset(exe, t0);
        ulong beforeElapsed = ElapsedSince(t0);

        now += 1;   // the new wake
        if (!tap.PumpUntil(() => CountSaid(h, "tick") == 1, Cap))
            throw new InvalidOperationException("the re-armed timer never ticked: " + h.Diagnose(item));
        ulong rearmedAt = state.TimerLastScheduledOn - t0;
        RequireTimer(rearmedAt == 5500, "the tick's delivery re-armed the timer " + rearmedAt + " ms out, not 5500");
        int afterTicks = CountSaid(h, "tick");
        int afterHandles = TimerHandles(exe);
        string afterQueue = QueueText(tap);
        ulong? afterWake = NextWakeOffset(exe, t0);
        RequireTimer(afterWake == 6000, "the next wake is " + WakeText(afterWake) + " ms out, not 6000");
        ulong afterElapsed = ElapsedSince(t0);

        var sb = new StringBuilder();
        Line(sb, "section replace");
        Line(sb, "armed interval " + armedInterval + " handles " + armedHandles + " wake " + WakeText(armedWake));
        Line(sb, "step " + fireElapsed + " ticks " + fireTicks + " handles " + fireHandles + " queue " + fireQueue
             + " wake " + WakeText(fireWake));
        Line(sb, "rearm " + rearmElapsed + " ticks " + rearmTicks + " handles " + rearmHandles + " queue " + rearmQueue
             + " wake " + WakeText(rearmWake) + " armed-at " + armedAt + " interval " + rearmInterval);
        Line(sb, "step " + beforeElapsed + " ticks " + beforeTicks + " handles " + beforeHandles + " queue " + beforeQueue
             + " wake " + WakeText(beforeWake));
        Line(sb, "step " + afterElapsed + " ticks " + afterTicks + " handles " + afterHandles + " queue " + afterQueue
             + " wake " + WakeText(afterWake) + " armed-at " + rearmedAt);
        AppendTrace(sb, h, tap, item);
        return new Section(h.Engine.Name, sb.ToString());
    }

    /// <summary>The section's event trace, said lines, queue and run state.</summary>
    private static void AppendTrace(StringBuilder sb, SchedulerHarness h, EventTap tap, UUID item)
    {
        foreach (string e in tap.Log) Line(sb, "event " + e);
        foreach (string s in ScriptLines(h)) Line(sb, "said " + s);
        Line(sb, "queue " + tap.Queue().Count);
        Line(sb, "runstate " + h.RunStateOf(item));
    }

    private static void RequireTimer(bool ok, string problem)
    {
        if (!ok) throw new InvalidOperationException("script oracle timer run: " + problem);
    }

    /// <summary>
    /// A harness for the timer run: the chat throttle off, so the frozen clock
    /// never meets llSay's 15 ms pause, and no per-script listen-event cap, so the
    /// driving lines are never refused whatever the frozen clock does to a rate
    /// window. The reset run's harness, under the timer run's name.
    /// </summary>
    private static SchedulerHarness TimerHarness(bool yengine)
    {
        var h = new SchedulerHarness(
            cfg => cfg.Configs["InWorldz.Phlox"].Set("ChatThrottle", "false"), withYEngine: yengine);
        RequireEngines(h, yengine);
        h.Engine.ListenManager.MaxListenEventsPerSecond = 0;
        return h;
    }

    private static RuntimeState TimerState(SchedulerHarness h, UUID item)
        => (RuntimeState)(h.StateOf(item)
            ?? throw new InvalidOperationException("the timer script has no state: " + h.Diagnose(item)));

    /// <summary>
    /// The engine's own next sleep-heap wake as an offset from the section's
    /// frozen-clock reading, or null when the heap holds nothing. The same reading
    /// the scheduler itself uses for DoWork's wake time
    /// (m_SleepHeap.Count &gt; 0 ? FindMin().ReadyOn : MaxValue,
    /// PhloxExecutionScheduler.cs 1372): the sleep heap carries the timer wakes,
    /// the llSleep wakes, the touch repeats and the minimum-delay wakes - the
    /// wakes that belong to the script. The WorkStatus next wake also takes the
    /// scheduler's internal polling deadlines (the 60 s experience-state read,
    /// ProcessExperienceStates), which are not the script's wakes, so the
    /// recording reads the heap directly. SleepEntry is private, so the entry is
    /// read reflectively: FindMin's boxed ReadyOn.
    /// </summary>
    private static ulong? NextWakeOffset(PhloxExecutionScheduler exe, ulong t0)
    {
        object heap = exe.GetType().GetField("m_SleepHeap", BindingFlags.NonPublic | BindingFlags.Instance)!
            .GetValue(exe)!;
        Type heapType = heap.GetType();
        int count = heapType.GetProperty("Count") is PropertyInfo countProperty
            ? (int)countProperty.GetValue(heap)!
            : (int)heapType.GetField("Count", BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.Instance)!
                  .GetValue(heap)!;
        if (count == 0) return null;
        object min = heapType.GetMethod("FindMin", Type.EmptyTypes)!.Invoke(heap, null);
        if (min == null) return null;
        object readyOn = min.GetType().GetField("ReadyOn")!.GetValue(min)!;
        return Convert.ToUInt64(readyOn) - t0;
    }

    private static string WakeText(ulong? offset)
        => offset.HasValue ? offset.Value.ToString(CultureInfo.InvariantCulture) : "none";

    /// <summary>
    /// The frozen clock's own reading, as an offset from the section's start.
    /// The elapsed a step, deliver or rearm line records: the recorded number is
    /// the clock's reading at the step, so it can never disagree with the clock
    /// it labels the way a typed literal can.
    /// </summary>
    private static ulong ElapsedSince(ulong t0) => InWorldz.Phlox.Util.Clock.Now - t0;

    /// <summary>The script's queue as a recorded phrase: a count, and the event types when any wait.</summary>
    private static string QueueText(EventTap tap)
    {
        List<PostedEvent> queue = tap.Queue();
        if (queue.Count == 0) return "0";
        return queue.Count + " " + string.Join(" ", queue.Select(q => q.EventType.ToString()));
    }
    // ── Helpers ───────────────────────────────────────────────────────────────

    /// <summary>
    /// A harness for the reset run: the chat throttle off, so that only the reset throttle can put a
    /// script to sleep, and no per-script listen-event cap, so the few driving lines are never refused
    /// whatever the frozen clock does to a rate window.
    /// </summary>
    private static SchedulerHarness ResetHarness(bool yengine)
    {
        var h = new SchedulerHarness(
            cfg => cfg.Configs["InWorldz.Phlox"].Set("ChatThrottle", "false"), withYEngine: yengine);
        RequireEngines(h, yengine);
        h.Engine.ListenManager.MaxListenEventsPerSecond = 0;
        return h;
    }

    /// <summary>One line of chat on the driving channel, as a resident would say it.</summary>
    private static void Drive(SchedulerHarness h, string message)
        => h.Scene.SimChat(message, ChatTypeEnum.Region, 7, h.Prim.AbsolutePosition, "tester", UUID.Random(), false);

    /// <summary>The lines the script said on channel 0, in order. The driving lines are on channel 7.</summary>
    private static string[] ScriptLines(SchedulerHarness h)
        => h.SaidOn.Where(s => s.Channel == 0).Select(s => s.Message).ToArray();

    private static int CountSaid(SchedulerHarness h, string line)
        => h.SaidOn.Count(s => s.Channel == 0 && s.Message == line);

    private static PhloxExecutionScheduler ExeScheduler(SchedulerHarness h)
        => (PhloxExecutionScheduler)h.Engine.GetType()
            .GetField("m_ExeScheduler", BindingFlags.NonPublic | BindingFlags.Instance)!
            .GetValue(h.Engine)!;

    private static int TimerHandles(PhloxExecutionScheduler exe)
    {
        var handles = exe.GetType().GetField("m_TimerHandles", BindingFlags.NonPublic | BindingFlags.Instance)!
            .GetValue(exe);
        return ((System.Collections.ICollection)handles).Count;
    }

    /// <summary>The min-delay wakes the scheduler has armed, one per script at most (TrackMinDelayWake).</summary>
    private static int MinDelayWakes(PhloxExecutionScheduler exe)
    {
        var handles = exe.GetType().GetField("m_MinDelayHandles", BindingFlags.NonPublic | BindingFlags.Instance)!
            .GetValue(exe);
        return ((System.Collections.ICollection)handles).Count;
    }

    /// <summary>
    /// Waits for the engine's per-prim delivery lanes to empty. The object events
    /// the scene raises (a grab, a changed event) reach the scheduler through a
    /// thread pool work item per prim (PhloxEngine.PostObjectEvent), counted in
    /// ObjectPostsInFlight - the seam the engine exposes so a test does not read
    /// a queue while a post is still on its way. A pump that ran a handler before
    /// the lane had posted it would run it before the tap wrapped its Completed,
    /// so every stimulus is followed by this wait.
    /// </summary>
    private static void LanesDrained(PhloxEngine engine)
    {
        var until = DateTime.UtcNow + Cap;
        while (engine.ObjectPostsInFlight > 0)
        {
            if (DateTime.UtcNow >= until)
                throw new InvalidOperationException("script oracle min-delay run: an object event is still in flight after the wait");
            Thread.Sleep(1);
        }
    }

    private static int ResetSleeps(SchedulerHarness h, UUID item) => h.ApiFor(item).ResetSleepCount;

    private static void Require(bool ok, string problem)
    {
        if (!ok) throw new InvalidOperationException("script oracle reset run: " + problem);
    }

    private static void RequireEngines(SchedulerHarness h, bool yengine)
    {
        if (yengine != (h.YEngine != null))
            throw new InvalidOperationException("YEngine is " + (h.YEngine != null ? "up" : "not up") + " on the scene");
        if (yengine) Console.WriteLine("script oracle: YEngine is on the scene, registered before Phlox");
    }

    private static void Line(StringBuilder sb, string line) => sb.Append(line).Append('\n');

    private static string V(Vector3 v) => F(v.X) + " " + F(v.Y) + " " + F(v.Z);

    private static string F(float f) => f.ToString("R", CultureInfo.InvariantCulture);

    private static string Hex(byte[] bytes) => Convert.ToHexString(bytes).ToLowerInvariant();

    private sealed class Ref<T> { public T Value; }
}

/// <summary>
/// Pumps the harness's two schedulers by hand and sees every event posted to one script. After the loader's DoWork
/// (which posts a fresh script's state_entry, PhloxExecutionScheduler.FinishedLoading) and before the execution
/// scheduler's, the pending posts are read and each one's Completed is wrapped. The scheduler calls Completed once,
/// when the handler finished (the event is then the script's RunningEvent, TransitionToWait) or when the event was
/// dropped. After every pass the running event is checked against what was seen, so an event that bypassed the tap
/// stops the run.
/// <para>
/// Reading the pending list between passes is not enough on its own: a timer wake posts its event inside an
/// execution-scheduler pass (CheckSleepingScripts) and ProcessEventQueue delivers it in that same pass, so the
/// handler would run unseen. The tap therefore also wraps the scheduler's work-arrived callback, which PostEvent
/// calls once the post is in the pending list, and taps there too. An event is wrapped the moment it is posted,
/// whether the post came from between passes or from inside one; the passes themselves are untouched.
/// </para>
/// </summary>
internal sealed class EventTap
{
    private readonly SchedulerHarness m_h;
    private readonly UUID m_item;
    private readonly object m_loader;
    private readonly object m_exe;
    private readonly MethodInfo m_loaderWork;
    private readonly MethodInfo m_exeWork;
    private readonly FieldInfo m_pending;
    private readonly HashSet<PostedEvent> m_seen = new(ReferenceEqualityComparer.Instance);
    private readonly List<(SupportedEventList.Events Type, bool Ran)> m_done = new();
    private readonly List<int> m_changedMasks = new();

    public EventTap(SchedulerHarness h, UUID item)
    {
        m_h = h;
        m_item = item;
        m_loader = Field(h.Engine, "m_ScriptLoader");
        m_exe = Field(h.Engine, "m_ExeScheduler");
        m_loaderWork = m_loader.GetType().GetMethod("DoWork")!;
        m_exeWork = m_exe.GetType().GetMethod("DoWork")!;
        m_pending = m_exe.GetType().GetField("m_PendingEvents", BindingFlags.NonPublic | BindingFlags.Instance)!;
        HookPostedEvents();
    }

    /// <summary>
    /// Wraps the execution scheduler's work-arrived callback so <see cref="Tap" /> also runs the moment
    /// <c>PostEvent</c> has put a post in the pending list. A timer wake posts its event inside a pass
    /// (CheckSleepingScripts) and the same pass delivers it, so between-pass sampling would never see it;
    /// with the hook the timer's Completed is wrapped as it is posted, and the scheduler calls it when
    /// the handler finished or the event was dropped. The hook only observes: the original callback runs
    /// first and the passes are untouched.
    /// </summary>
    private void HookPostedEvents()
    {
        FieldInfo field = m_exe.GetType().GetField("m_WorkArrived", BindingFlags.NonPublic | BindingFlags.Instance)!;
        WorkArrivedDelegate original = (WorkArrivedDelegate)field.GetValue(m_exe) ?? (() => { });
        WorkArrivedDelegate hooked = () =>
        {
            original();
            Tap();
        };
        field.SetValue(m_exe, hooked);
    }

    /// <summary>Completed events in order: the type, and "ran" or "dropped".</summary>
    public IEnumerable<string> Log
    {
        get { lock (m_done) return m_done.Select(d => d.Type + (d.Ran ? " ran" : " dropped")).ToArray(); }
    }

    /// <summary>The masks of the changed events the tap saw, in post order — each
    /// read from the posted event's own argument, not from the recorder.</summary>
    public List<int> ChangedMasks
    {
        get { lock (m_changedMasks) return m_changedMasks.ToList(); }
    }

    public bool Finished(SupportedEventList.Events type)
    {
        lock (m_done) return m_done.Any(d => d.Type == type);
    }

    public bool PumpUntil(Func<bool> done, TimeSpan cap)
    {
        var until = DateTime.UtcNow + cap;
        while (!done())
        {
            if (DateTime.UtcNow >= until) return false;
            if (!PumpOnce()) Thread.Sleep(1);
        }
        return true;
    }

    public void PumpFor(TimeSpan how)
    {
        var until = DateTime.UtcNow + how;
        while (DateTime.UtcNow < until)
            if (!PumpOnce()) Thread.Sleep(1);
    }

    /// <summary>One DoWork of the execution scheduler alone.</summary>
    public void ExePass()
    {
        m_exeWork.Invoke(m_exe, null);
        CheckRunning();
    }

    private bool PumpOnce()
    {
        object l = m_loaderWork.Invoke(m_loader, null);
        Tap();
        object e = m_exeWork.Invoke(m_exe, null);
        CheckRunning();
        return Pending(l) || Pending(e);
    }

    private void Tap()
    {
        object queue = m_pending.GetValue(m_exe)!;
        lock (queue)
        {
            foreach (object pe in (IEnumerable)queue)
            {
                var item = (UUID)pe.GetType().GetField("ItemId")!.GetValue(pe)!;
                var evt = (PostedEvent)pe.GetType().GetField("Evt")!.GetValue(pe)!;
                if (item != m_item || !m_seen.Add(evt)) continue;
                if (evt.EventType == SupportedEventList.Events.CHANGED && evt.Args is { Length: > 0 })
                {
                    int mask = Convert.ToInt32(evt.Args[0], CultureInfo.InvariantCulture);
                    lock (m_changedMasks) m_changedMasks.Add(mask);
                }
                Action earlier = evt.Completed;
                evt.Completed = () =>
                {
                    bool ran = ReferenceEquals(RunningEvent(), evt);
                    lock (m_done) m_done.Add((evt.EventType, ran));
                    earlier?.Invoke();
                };
            }
        }
    }

    private void CheckRunning()
    {
        PostedEvent running = RunningEvent();
        if (running != null && !m_seen.Contains(running))
            throw new InvalidOperationException("an event ran that the tap did not see: " + running.EventType);
    }

    private object State()
    {
        object interp = m_h.InterpreterFor(m_item);
        return interp?.GetType().GetProperty("ScriptState")?.GetValue(interp);
    }

    private PostedEvent RunningEvent()
    {
        object state = State();
        return state == null ? null : (PostedEvent)state.GetType().GetField("RunningEvent")!.GetValue(state);
    }

    /// <summary>The script's own queue (RuntimeState.EventQueue), front first.</summary>
    public List<PostedEvent> Queue()
    {
        object state = State() ?? throw new InvalidOperationException("no interpreter");
        object lockObj = state.GetType().GetField("EventQueueLock")!.GetValue(state)!;
        var queue = (IEnumerable)state.GetType().GetField("EventQueue")!.GetValue(state)!;
        lock (lockObj) return queue.Cast<PostedEvent>().ToList();
    }

    private static object Field(object o, string name)
        => o.GetType().GetField(name, BindingFlags.NonPublic | BindingFlags.Instance)!.GetValue(o)!;

    private static bool Pending(object status)
        => (bool)(status.GetType().GetField("WorkIsPending")?.GetValue(status)
                  ?? status.GetType().GetProperty("WorkIsPending")?.GetValue(status)
                  ?? false);
}

/// <summary>
/// A service call the run holds open: the stub blocks on it until the run opens it, so a call is
/// outstanding for exactly as long as the run says and no assertion rests on how long a wait happened
/// to last. The wait is capped (<see cref="SafetyCapSeconds"/>) so a scheduler that ran the call
/// somewhere the run cannot see fails the run instead of hanging it. A gate built with a
/// <see cref="GateDrain"/> hands that drain the outcome of its own bounded teardown drain, so a cap
/// that expires fails the run rather than passing with a call in flight. The seam follows the pin's
/// own tests (Tests/InWorldz.Phlox.Tests/ServiceCallDeferralTests.cs, ServiceGate, MPL-2.0, not
/// copied).
/// </summary>
internal sealed class Gate : IDisposable
{
    public const int SafetyCapSeconds = 60;
    private readonly ManualResetEventSlim m_open = new(false);
    private int m_entered;
    private int m_inside;
    private int m_busy;

    /// <summary>
    /// True when <see cref="Dispose"/>'s bounded drain gave up with a call still held, and how many
    /// were held when it did. Dispose does not throw on it - Dispose runs while a failing run is
    /// still unwinding and a throw there would replace that failure's message - so the run asks the
    /// drain that watches it, and the drain fails the run.
    /// </summary>
    public bool DrainTimedOut { get; private set; }

    /// <summary>The calls still held when the drain gave up; 0 when it did not.</summary>
    public int DrainStuck { get; private set; }

    private readonly TimeSpan m_drainCap;

    /// <summary>A gate the named run's drain watches, so a timed-out drain fails that run.</summary>
    public Gate(GateDrain drain) : this(drain, TimeSpan.FromSeconds(SafetyCapSeconds))
    {
    }

    /// <summary>The same gate with its drain's bound lowered. Only
    /// <c>RequireDrainVerdictFires</c> uses it: the cap-expiry path otherwise runs only when
    /// something has already gone wrong, so a mistake in it - a flag never set, a verdict that
    /// does not throw - would pass every run silently.</summary>
    internal Gate(GateDrain drain, TimeSpan drainCap)
    {
        m_drainCap = drainCap;
        drain.Add(this);
    }

    /// <summary>How many calls have reached the gate.</summary>
    public int Entered => Volatile.Read(ref m_entered);

    /// <summary>How many calls are waiting at the gate right now.</summary>
    public int Inside => Volatile.Read(ref m_inside);

    /// <summary>
    /// How many gated calls the proxy holds right now: one waiting at the gate or one past it
    /// and running the real call. Pass() leaves the count before the real call runs, so the
    /// drain waits on this, not on Inside.
    /// </summary>
    public int Busy => Volatile.Read(ref m_busy);

    internal void Enter() => Interlocked.Increment(ref m_busy);

    internal void Leave() => Interlocked.Decrement(ref m_busy);

    internal void Pass()
    {
        Interlocked.Increment(ref m_inside);
        try
        {
            Interlocked.Increment(ref m_entered);
            if (!m_open.Wait(TimeSpan.FromSeconds(SafetyCapSeconds)))
                throw new TimeoutException("the gate was never opened within its safety cap");
        }
        finally
        {
            Interlocked.Decrement(ref m_inside);
        }
    }

    public void Open() => m_open.Set();

    /// <summary>
    /// Opens the gate and lets every call the proxy holds finish before the run's harness is
    /// torn down: a run that fails between the gate and its end would otherwise dispose the
    /// scene while a lane thread is waiting at the gate or still running a gated call. The
    /// wait is bounded by the same safety cap as Pass()'s. A cap that expires is reported on
    /// stderr and recorded on this gate rather than thrown, because Dispose runs while the
    /// run's own failure is still unwinding and a throw here would replace that failure's
    /// message; the run's <see cref="GateDrain"/> turns the record into a failure as soon as
    /// the section's gates are disposed - after every section, not only after the last - so a
    /// timed-out drain stops the run before the next harness is built and a recording is never
    /// written with a call still in flight.
    /// </summary>
    public void Dispose()
    {
        m_open.Set();
        var waited = TimeSpan.Zero;
        var step = TimeSpan.FromMilliseconds(10);
        while (Busy > 0 && waited < m_drainCap)
        {
            Thread.Sleep(step);
            waited += step;
        }
        if (Busy > 0)
        {
            DrainTimedOut = true;
            DrainStuck = Busy;
            Console.Error.WriteLine(
                "script oracle: the gate's drain waited its " + m_drainCap.TotalSeconds +
                " s safety cap; " + Busy + " gated call(s) may still be running when the harness goes down.");
        }
    }
}

/// <summary>
/// The gates one service run opened, and the run's verdict on them. A gate whose teardown drain
/// gave up with a call still held records that on itself; the run asks here after every section's
/// gates are disposed - by then no gated call of that section can be running - and fails, so a
/// timed-out drain stops the run before the next section's harness is built and a run whose calls
/// did not drain never writes its recording. The verdict lives here rather than in
/// <see cref="Gate.Dispose"/> because Dispose runs while a failing run is still unwinding, and a
/// throw there would replace that failure's message with this one.
/// </summary>
internal sealed class GateDrain
{
    private readonly List<Gate> m_gates = new();

    /// <summary>Watches one gate's teardown drain.</summary>
    public void Add(Gate gate) => m_gates.Add(gate);

    /// <summary>
    /// Fails the run when any gate's drain gave up with a call still held. The message carries the
    /// headcount, so a failure says how much of the run was in flight and not only that some was.
    /// </summary>
    public void RequireDrained()
    {
        List<Gate> stuck = m_gates.Where(gate => gate.DrainTimedOut).ToList();
        if (stuck.Count == 0) return;
        throw new InvalidOperationException(
            "script oracle service run: " + stuck.Count + " of " + m_gates.Count
            + " gate(s) still held " + stuck.Sum(gate => gate.DrainStuck)
            + " call(s) after their bounded drain; the recording is not written, because a gated"
            + " call may still have been running against the scene");
    }
}

/// <summary>
/// Wraps a service interface and holds chosen calls at a gate: the real service runs behind the stub,
/// so the values are real and only the latency is injected. As the pin's DelayProxy (ServiceCallDeferralTests.cs).
/// </summary>
internal class GateProxy<T> : DispatchProxy where T : class
{
    private T m_inner;
    private Func<MethodInfo, object[], Gate> m_gateFor;

    public static T Wrap(T inner, Func<MethodInfo, object[], Gate> gateFor)
    {
        T proxy = Create<T, GateProxy<T>>();
        var dp = (GateProxy<T>)(object)proxy;
        dp.m_inner = inner;
        dp.m_gateFor = gateFor;
        return proxy;
    }

    protected override object Invoke(MethodInfo method, object[] args)
    {
        Gate gate = m_gateFor(method, args);
        // The gate is held across the whole call - the wait at the gate and the real call
        // after it - so Gate.Dispose can wait for every gated call to be done before the
        // harness goes down.
        if (gate != null) gate.Enter();
        try
        {
            if (gate != null) gate.Pass();
            return method.Invoke(m_inner, args);
        }
        catch (TargetInvocationException e)
        {
            ExceptionDispatchInfo.Capture(e.InnerException).Throw();
            throw;
        }
        finally
        {
            if (gate != null) gate.Leave();
        }
    }
}
