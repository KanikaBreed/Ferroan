// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// regex-calls.txt: Q347's four regex calls (P4.F1.13), eight sections, each one
// run on the pin's engine under its own [OSSL] configuration.
//
// `pin` names the revision and `engine` the engine every section ran on. Each
// `section <name>` opens one run: `script` is the SHA-256 of the LSL source the
// section ran (the file under its own name), `asset` the fixed script asset key
// the run rez's with — a kill shout speaks it (TerminateWithError,
// PhloxExecutionScheduler.cs 3452-3476) — `said` lines are the channel and the
// message bytes in hex in the order the engine made them, the script's own says
// on channel 0 and every ShoutError on DEBUG_CHANNEL (2147483647), and `queue`
// the pin's per-script event queue after the run.
//
// A section whose script survives ends with `run-state Waiting`; one the pin
// stops ends with `status`, the pin's GetStatus line whose `terminated=` field
// is the engine's message, and `on-run-queue false`.
//
// The sections and what each one pins:
//
//   answers            the default configuration, where osMatchString and
//                      osReplaceString stand at VeryLow and osRegexIsMatch at
//                      Low above the region's VeryLow ceiling: the four calls'
//                      ordinary answers. The group walk (group 0 first, the
//                      value then the index, every match), the start's clamp and
//                      its outside branch, the replace's count and start, every
//                      iwMatchString type including the default, the type 2
//                      first-match-length quirk on a subject ending in a line
//                      terminator, the five top-level alternations the ungrouped
//                      "^" + pattern + "$" wrap lets start past unit 0 (one of
//                      them answers 1 where a test on the match's index answers
//                      0), and the culture shapes under the en-US
//                      culture the runs take (Culture.cs 84) — the decomposed
//                      pair against the plain letter, the trailing ignorable,
//                      and the all-ignorable pattern the runtime's vacuous
//                      search answers 0 for, so the type answers 1.
//   is-match           the same call with `Allow_osRegexIsMatch = true`, the one
//                      configuration that lets the Low-gated call through, and
//                      a pattern that does not parse: the bare catch shouts
//                      "Possible invalid regular expression detected." and the
//                      script goes on.
//   is-match-denied    the default configuration: the gate refuses the Low call
//                      before its body runs (LSLSystemAPI.cs 12421), so the
//                      script stops with the threat-level text and "after" is
//                      never said.
//   is-match-off       `Allow_osRegexIsMatch = false`: the same script stops with
//                      the region-configuration text instead (OsslGate.cs 213).
//   match-kill         a pattern that does not parse in osMatchString. Nothing
//                      between 12387 and 12396 catches it, so the script stops
//                      with the engine's own wording.
//   replace-kill       a count under -1 in osReplaceString: the engine's
//                      ArgumentOutOfRange text, and the parse-before-count order
//                      the probe measured (a pattern that does not parse stops
//                      even with that count).
//   iw-kill            a pattern that does not parse in iwMatchString at type 4.
//                      The function has no gate and its body catches only the
//                      timeout, so the script stops.
//   timeouts           the catastrophic pattern `(a+)+b` against forty a's, once
//                      per call: each shouts "regex timed out" and answers what
//                      its catch answers — the empty list, 0, the source, 0 —
//                      and the script goes on. The last line is the same pattern
//                      escaped at type 3, which cannot backtrack and answers 0
//                      with no shout.
//
// `crates/ferroan-scripting/tests/regex_calls.rs` replays every section: the
// digest, the pin, the engine and each script hash, then the same source on the
// patched engine under the same configuration, comparing every say's bytes, the
// stop's reason and the run state.

namespace Ferroan.ScriptOracle;

internal static partial class Program
{
    private sealed class RegexCallsSet : RecordingSet
    {
        public override string Name => "regex-calls";

        public override string Record(string revision, bool yengine) => RunRegexCalls(revision, yengine);

        public override IEnumerable<(string Name, string Text)> Inputs =>
            new[]
            {
                ("regex-answers.lsl", AnswersScript),
                ("regex-is-match.lsl", IsMatchScript),
                ("regex-denied.lsl", DeniedScript),
                ("regex-match-kill.lsl", MatchKillScript),
                ("regex-replace-kill.lsl", ReplaceKillScript),
                ("regex-iw-kill.lsl", IwKillScript),
                ("regex-timeouts.lsl", TimeoutsScript),
            };
    }

    // The asset keys the stopping sections rez with (Q347). The kill shout
    // carries the script's asset key, so each section holds its own and the
    // recording reproduces.
    private static readonly UUID DeniedAsset = new("00000000-0000-0000-0000-000000007341");
    private static readonly UUID MatchKillAsset = new("00000000-0000-0000-0000-000000007342");
    private static readonly UUID ReplaceKillAsset = new("00000000-0000-0000-0000-000000007343");
    private static readonly UUID IwKillAsset = new("00000000-0000-0000-0000-000000007344");

    // Forty a's, the subject every timeout case runs against: `(a+)+b` against
    // it costs the engine past its 250 ms match timeout (ScriptRegex.cs).
    private static readonly string RunOfA = new string('a', 40);

    // The subject of the shape that tells type 2's one Match from the search
    // after it: an `a` the first branch of `a|(b+)+c` takes at unit 0, and
    // forty `b` characters the second branch's nested quantifier spends the
    // whole 250 ms deadline on.
    private static readonly string SplitSubject = "a" + new string('b', 40);

    // The list rendering the two scripts share. `llList2CSV` is declared in
    // the engine's builtins table and implemented by neither the pin's engine
    // nor Ferroan's, so a script that calls it faults at run time; the helper
    // walks the list with the two functions both engines do implement and
    // writes the same comma-separated text. It is a top-level function with
    // its loop variable declared before the for, as `json.lsl` and `vec.lsl`
    // carry theirs: Phlox's grammar takes event definitions only in a state
    // block, and a for-init is an expression, not a declaration
    // (grammar/LSL.g: stateBlockContent, funcDef, forStmt).
    private const string ListHelper =
        "string items(list v)\n"
        + "{\n"
        + "    integer n = llGetListLength(v);\n"
        + "    string s = \"\";\n"
        + "    integer i;\n"
        + "    for (i = 0; i < n; i++)\n"
        + "    {\n"
        + "        if (i > 0) s = s + \", \";\n"
        + "        s = s + llList2String(v, i);\n"
        + "    }\n"
        + "    return s;\n"
        + "}\n\n";

    // The ordinary answers, under the configuration the shipped ini leaves:
    // AllowOSFunctions true and OSFunctionThreatLevel VeryLow, so the two
    // VeryLow calls through and the Low one refused (its own section). The
    // culture strings are built at run time with llChar, as strings.txt does.
    private const string AnswersScript =
        ListHelper + "default\n{\n    state_entry()\n    {\n"
        + "        string zw = llChar(8203);\n"
        + "        string mk = llChar(769);\n"
        + "        string e9 = llChar(233);\n"
        + "        string ed = \"e\" + mk;\n"
        + "        llSay(0, \"match=\" + items(osMatchString(\"hello world\", \"o\", 0)));\n"
        + "        llSay(0, \"groups=\" + items(osMatchString(\"abc\", \"(b)(c)\", 0)));\n"
        + "        llSay(0, \"group-skip=\" + items(osMatchString(\"abc\", \"(b)|q(z)?\", 0)));\n"
        + "        llSay(0, \"nomatch=\" + items(osMatchString(\"abc\", \"z\", 0)));\n"
        + "        llSay(0, \"start=\" + items(osMatchString(\"abcabc\", \"b\", -3)));\n"
        + "        llSay(0, \"outside=\" + items(osMatchString(\"abcabc\", \"b\", 6)));\n"
        + "        llSay(0, \"empty-src=\" + items(osMatchString(\"\", \"a\", 0)));\n"
        + "        llSay(0, \"replace=\" + osReplaceString(\"abcabc\", \"b\", \"X\", 2, 0));\n"
        + "        llSay(0, \"replace-all=\" + osReplaceString(\"abcabc\", \"b\", \"X\", -1, 0));\n"
        + "        llSay(0, \"replace-none=\" + osReplaceString(\"abcabc\", \"b\", \"X\", 0, 0));\n"
        + "        llSay(0, \"replace-empty=\" + osReplaceString(\"abcabc\", \"b\", \"\", 2, 0));\n"
        + "        llSay(0, \"replace-start=\" + osReplaceString(\"abcabc\", \"b\", \"X\", 1, -3));\n"
        + "        llSay(0, \"replace-outside=\" + osReplaceString(\"abcabc\", \"b\", \"X\", 1, 99));\n"
        + "        llSay(0, \"iw-head=\" + (string)iwMatchString(\"abc\", \"ab\", 0));\n"
        + "        llSay(0, \"iw-tail=\" + (string)iwMatchString(\"abc\", \"bc\", 1));\n"
        + "        llSay(0, \"iw-equal=\" + (string)iwMatchString(\"abc\", \"abc\", -1));\n"
        + "        llSay(0, \"iw-equal-case=\" + (string)iwMatchString(\"AB\", \"ab\", -1));\n"
        + "        llSay(0, \"iw-include=\" + (string)iwMatchString(\"abc\", \"b\", -2));\n"
        + "        llSay(0, \"iw-include-miss=\" + (string)iwMatchString(\"abc\", \"z\", -2));\n"
        + "        llSay(0, \"iw-regex=\" + (string)iwMatchString(\"abc\", \"a.c\", 2));\n"
        + "        llSay(0, \"iw-regex-whole=\" + (string)iwMatchString(\"aaa\", \"a*\", 2));\n"
        + "        llSay(0, \"iw-regex-newline=\" + (string)iwMatchString(\"\\n\", \"a*\", 2));\n"
        + "        llSay(0, \"iw-regex-alt=\" + (string)iwMatchString(\"ay\", \"x|y\", 2));\n"
        + "        llSay(0, \"iw-regex-alt-miss=\" + (string)iwMatchString(\"a\", \"x|y\", 2));\n"
        + "        llSay(0, \"iw-regex-alt-last=\" + (string)iwMatchString(\"b\", \"a|b\", 2));\n"
        + "        llSay(0, \"iw-regex-alt-first=\" + (string)iwMatchString(\"abc\", \"a|c\", 2));\n"
        + "        llSay(0, \"iw-regex-alt-both=\" + (string)iwMatchString(\"xy\", \"x|y\", 2));\n"
        + "        llSay(0, \"iw-count=\" + (string)iwMatchString(\"aaa\", \"a\", 4));\n"
        + "        llSay(0, \"iw-count-overlap=\" + (string)iwMatchString(\"aaa\", \"aa\", 4));\n"
        + "        llSay(0, \"iw-escaped=\" + (string)iwMatchString(\"a.c xac\", \"a.c\", 3));\n"
        + "        llSay(0, \"iw-default=\" + (string)iwMatchString(\"abc\", \"b\", 7));\n"
        + "        llSay(0, \"iw-empty-both=\" + (string)iwMatchString(\"\", \"\", 1));\n"
        + "        llSay(0, \"iw-empty-one=\" + (string)iwMatchString(\"\", \"a\", 4));\n"
        + "        llSay(0, \"iw-head-e9=\" + (string)iwMatchString(e9 + \"X\", \"e\", 0));\n"
        + "        llSay(0, \"iw-head-ed=\" + (string)iwMatchString(ed + \"X\", \"e\", 0));\n"
        + "        llSay(0, \"iw-head-ed-whole=\" + (string)iwMatchString(ed, \"e\", 0));\n"
        + "        llSay(0, \"iw-tail-mark=\" + (string)iwMatchString(ed, mk, 1));\n"
        + "        llSay(0, \"iw-tail-e9-mark=\" + (string)iwMatchString(e9, mk, 1));\n"
        + "        llSay(0, \"iw-tail-zw=\" + (string)iwMatchString(\"ab\" + zw, \"abc\", 1));\n"
        + "        llSay(0, \"iw-tail-lead-zw=\" + (string)iwMatchString(zw + \"abc\", \"abc\", 1));\n"
        + "        llSay(0, \"iw-tail-e9-zw=\" + (string)iwMatchString(e9 + zw, \"e\", 1));\n"
        + "        llSay(0, \"iw-include-vacuous=\" + (string)iwMatchString(\"abc\", zw, -2));\n"
        + "        llSay(0, \"iw-include-zw=\" + (string)iwMatchString(zw, zw, -2));\n"
        + "        llSay(0, \"iw-include-inner=\" + (string)iwMatchString(\"a\" + zw + \"bc\", \"ab\", -2));\n"
        + "        llSay(0, \"done\");\n"
        + "    }\n}\n";

    // The Low-gated call with `Allow_osRegexIsMatch = true`, and the bare
    // catch: a pattern that does not parse shouts and answers 0.
    private const string IsMatchScript =
        "default\n{\n    state_entry()\n    {\n"
        + "        llSay(0, \"is-match=\" + (string)osRegexIsMatch(\"abc\", \"^a\"));\n"
        + "        llSay(0, \"is-match-miss=\" + (string)osRegexIsMatch(\"abc\", \"^b\"));\n"
        + "        llSay(0, \"is-match-anywhere=\" + (string)osRegexIsMatch(\"abc\", \"b\"));\n"
        + "        llSay(0, \"is-match-bad=\" + (string)osRegexIsMatch(\"abc\", \"(a\"));\n"
        + "        llSay(0, \"is-match-quantifier=\" + (string)osRegexIsMatch(\"abc\", \"*\"));\n"
        + "        llSay(0, \"done\");\n"
        + "    }\n}\n";

    // The same script for both gate sections: what changes is the
    // configuration, not the call. "after" is never said.
    private const string DeniedScript =
        "default\n{\n    state_entry()\n    {\n"
        + "        llSay(0, \"before\");\n"
        + "        integer i = osRegexIsMatch(\"abc\", \"^a\");\n"
        + "        llSay(0, \"after \" + (string)i);\n"
        + "    }\n}\n";

    // A pattern that does not parse in osMatchString: nothing between the try
    // and its one catch takes it (12387-12396), so the script stops.
    private const string MatchKillScript =
        "default\n{\n    state_entry()\n    {\n"
        + "        llSay(0, \"before\");\n"
        + "        list l = osMatchString(\"abc\", \"(a\", 0);\n"
        + "        llSay(0, \"after \" + (string)llGetListLength(l));\n"
        + "    }\n}\n";

    // A count under -1 in osReplaceString. The count is written as a literal
    // here because the call's own start check runs first and a start outside
    // the source would answer it before the engine reads the count.
    private const string ReplaceKillScript =
        "default\n{\n    state_entry()\n    {\n"
        + "        llSay(0, \"before\");\n"
        + "        string s = osReplaceString(\"abc\", \"a\", \"y\", -2, 0);\n"
        + "        llSay(0, \"after \" + s);\n"
        + "    }\n}\n";

    // A pattern that does not parse in iwMatchString at type 4: the function
    // has no gate and its one catch takes only the timeout (15649-15653).
    private const string IwKillScript =
        "default\n{\n    state_entry()\n    {\n"
        + "        llSay(0, \"before\");\n"
        + "        integer i = iwMatchString(\"abc\", \"(a\", 4);\n"
        + "        llSay(0, \"after \" + (string)i);\n"
        + "    }\n}\n";

    // Every call against the pattern that backtracks past the match timeout,
    // then the same pattern escaped at type 3, which cannot backtrack, then
    // the shape whose first match is quick and whose next search is not: type 2
    // reads one Match and answers 1 with no shout, and type 4 counts the walk
    // and shouts.
    private static string TimeoutsScript =>
        ListHelper + "default\n{\n    state_entry()\n    {\n"
        + "        string run = \"" + RunOfA + "\";\n"
        + "        llSay(0, \"match=\" + items(osMatchString(run, \"(a+)+b\", 0)));\n"
        + "        llSay(0, \"is-match=\" + (string)osRegexIsMatch(run, \"(a+)+b\"));\n"
        + "        llSay(0, \"replace=\" + osReplaceString(run, \"(a+)+b\", \"y\", -1, 0));\n"
        + "        llSay(0, \"iw=\" + (string)iwMatchString(run, \"(a+)+b\", 4));\n"
        + "        llSay(0, \"iw-escaped=\" + (string)iwMatchString(run, \"(a+)+b\", 3));\n"
        + "        string split = \"" + SplitSubject + "\";\n"
        + "        llSay(0, \"iw-one-match=\" + (string)iwMatchString(split, \"a|(b+)+c\", 2));\n"
        + "        llSay(0, \"iw-walk-count=\" + (string)iwMatchString(split, \"a|(b+)+c\", 4));\n"
        + "        llSay(0, \"done\");\n"
        + "    }\n}\n";

    // One section: its configuration, its script, whether the pin stops it.
    private sealed record Plan(
        string Name,
        string Script,
        Action<IConfigSource> Configure,
        UUID Asset,
        bool Killed);

    private static readonly Plan[] Plans =
    {
        new("answers", AnswersScript, null, UUID.Zero, false),
        new(
            "is-match",
            IsMatchScript,
            cfg => cfg.AddConfig("OSSL").Set("Allow_osRegexIsMatch", "true"),
            UUID.Zero,
            false),
        new("is-match-denied", DeniedScript, null, DeniedAsset, true),
        new(
            "is-match-off",
            DeniedScript,
            cfg => cfg.AddConfig("OSSL").Set("Allow_osRegexIsMatch", "false"),
            DeniedAsset,
            true),
        new("match-kill", MatchKillScript, null, MatchKillAsset, true),
        new("replace-kill", ReplaceKillScript, null, ReplaceKillAsset, true),
        new("iw-kill", IwKillScript, null, IwKillAsset, true),
        new(
            "timeouts",
            TimeoutsScript,
            cfg => cfg.AddConfig("OSSL").Set("Allow_osRegexIsMatch", "true"),
            UUID.Zero,
            false),
    };

    private static string RunRegexCalls(string revision, bool yengine)
    {
        var sb = new StringBuilder();
        Line(sb, "pin " + revision);
        foreach (Plan plan in Plans)
            RunSection(sb, plan, yengine);
        return sb.ToString();
    }

    private static void RunSection(StringBuilder sb, Plan plan, bool yengine)
    {
        using var h = new SchedulerHarness(plan.Configure, withYEngine: yengine);
        RequireEngines(h, yengine);
        Line(sb, "engine " + h.Engine.Name);
        Line(sb, "section " + plan.Name);
        Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(plan.Script))));
        if (plan.Asset != UUID.Zero)
            Line(sb, "asset " + plan.Asset);

        UUID item = h.RezScript(plan.Script, plan.Asset);
        var tap = new EventTap(h, item);
        string state = plan.Killed ? "Killed" : "Waiting";
        if (!tap.PumpUntil(() => h.RunStateOf(item) == state, Cap))
            throw new InvalidOperationException(
                $"the {plan.Name} script did not reach {state}: " + h.Diagnose(item));
        // A fixed window after it, so chat that comes later is recorded too.
        tap.PumpFor(TimeSpan.FromMilliseconds(500));

        foreach (var (channel, message) in h.SaidOn)
            Line(sb, "said " + channel + " " + Hex(Encoding.UTF8.GetBytes(message)));

        if (plan.Killed)
        {
            // The stop the pin records for the dead script: RunState Killed,
            // the GeneralEnable flag off, the termination reason the engine's
            // message, and the script off the run queue.
            string status = h.StatusOf(item);
            if (!status.Contains("RunState=Killed") || !status.Contains("GeneralEnable=False"))
                throw new InvalidOperationException($"the {plan.Name} script's status is " + status);
            if (h.IsOnRunQueue(item))
                throw new InvalidOperationException($"the {plan.Name} script is still on the run queue");
            Line(sb, "status " + status);
            Line(sb, "on-run-queue false");
        }
        else
        {
            Line(sb, "run-state " + h.RunStateOf(item));
        }
        Line(sb, "queue " + tap.Queue().Count);
    }
}