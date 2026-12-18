// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// plainstrings.txt: the twelve plain string helpers of P4.F1.12 (Q346) in
// three sections. "cases": every answer of one script with fixed asset and
// item ids, each result one say on channel 7 as "label|value", and the last
// statement the five-argument osStringLastIndexOf whose clamped window
// would start before the string (TB167) - the pin's Phlox kills the script
// there and shouts the exception's exact message on DEBUG_CHANNEL, and
// that shout is part of the recording. "denied": with
// [OSSL] AllowOSFunctions = false, the four ungated helpers answer and the
// gated osStringStartsWith stops the script with the master switch's text.
// "kill": the row's kill on its own small script and asset, the way
// int-kill.txt records Q336's - the say before, the shout, the status with
// its terminated reason and the run queue - so the region path's replay
// stays under the start's 64-say outbox bound that the cases script, with
// its seventy-nine says, cannot. Non-ASCII strings are built at run time
// with llChar, so all three scripts stay ASCII. plainstrings-cases.lsl,
// plainstrings-denied.lsl and plainstrings-kill.lsl are the scripts;
// plainstrings.sha256 is the SHA-256 of plainstrings.txt alone, which the
// tool writes for every set (Q432). The Rust compare replays the three
// sections on the patched engine: every say byte for byte, the stop, the
// status and the queue.

namespace Ferroan.ScriptOracle;

internal static partial class Program
{
    private sealed class PlainStringsSet : RecordingSet
    {
        public override string Name => "plainstrings";

        public override string Record(string revision, bool yengine) => RunPlainStrings(revision, yengine);

        public override IEnumerable<(string Name, string Text)> Inputs =>
            new[]
            {
                ("plainstrings-cases.lsl", PlainStringsCasesScript),
                ("plainstrings-denied.lsl", PlainStringsDeniedScript),
                ("plainstrings-kill.lsl", PlainStringsKillScript),
            };
    }

    // The ids pin the runs the way Strings.cs and Ossl.cs pin theirs: the
    // harness's asset service is shared for the whole process, and two runs
    // that pin one id leave the later run's load reading the earlier run's
    // text. The kill shouts name the asset, so the ids are part of the
    // recording. None of the four is used by any other set.
    private static readonly UUID PlainStringsCasesAsset = new("00000000-0000-0000-0000-000000003461");
    private static readonly UUID PlainStringsCasesItem = new("00000000-0000-0000-0000-000000003462");
    private static readonly UUID PlainStringsDeniedAsset = new("00000000-0000-0000-0000-000000003463");
    private static readonly UUID PlainStringsKillAsset = new("00000000-0000-0000-0000-000000003464");

    // P4.F1.12 (Q346): the twelve helpers of the pure-function plan. The
    // collation rows are the edges the probes settled (docs/found/Q346.md,
    // rounds 3-9): a match may not end inside a source code point's
    // decomposition, ignorables are skipped, the case classes fold to the
    // recorded representative (the circled A folds to the ASCII A under the
    // ignore-case arm, the fullwidth A never does, and the sharp s folds to
    // nothing but itself), and the trailing rule reads the raw code point.
    // The search rows carry the plan's cases: offset 0 and count 0 on
    // osStringIndexOf (a number, because the body clamps the count before
    // the .NET call) and on osStringLastIndexOf (the shout and the stop),
    // the windows that straddle or clamp, and the two- and three-argument
    // osStringSubString forms the plan names. The last statement throws.
    private const string PlainStringsCasesScript = """
        // Q346 (P4.F1.12): the plain string helpers of the pure-function
        // plan, recorded on the pin. Non-ASCII strings are built at run
        // time with llChar, so this source stays ASCII. Every result is
        // one say on channel 7 as "label|value". The last statement
        // throws on purpose: Phlox kills the script there and shouts the
        // error on DEBUG_CHANNEL, and that shout is part of the recording.

        default {
            state_entry() {
                // osStringStartsWith and osStringEndsWith: ordinal and
                // ignore-case, and the empty-value guard of both.
                llSay(7, "sw.plain.cs|" + (string)osStringStartsWith("abc", "ab", 0));
                llSay(7, "sw.plain.ci|" + (string)osStringStartsWith("abc", "ab", 1));
                llSay(7, "sw.mid.cs|" + (string)osStringStartsWith("abc", "bc", 0));
                llSay(7, "sw.case.cs|" + (string)osStringStartsWith("ABC", "ab", 0));
                llSay(7, "sw.case.ci|" + (string)osStringStartsWith("ABC", "ab", 1));
                llSay(7, "sw.long.cs|" + (string)osStringStartsWith("ab", "abc", 0));
                llSay(7, "sw.emptyvalue.cs|" + (string)osStringStartsWith("abc", "", 0));
                llSay(7, "sw.emptyvalue.ci|" + (string)osStringStartsWith("", "", 1));
                llSay(7, "ew.suffix.cs|" + (string)osStringEndsWith("abc", "bc", 0));
                llSay(7, "ew.suffix.ci|" + (string)osStringEndsWith("ABC", "bc", 1));
                llSay(7, "ew.case.cs|" + (string)osStringEndsWith("ABC", "bc", 0));
                llSay(7, "ew.emptyvalue|" + (string)osStringEndsWith("abc", "", 0));

                // The collation edges, both arms where they differ.
                llSay(7, "sw.decomp.boundary|" + (string)osStringStartsWith("e" + llChar(769) + "c", "e", 0));
                llSay(7, "sw.egrave.ci|" + (string)osStringStartsWith(llChar(233) + "x", llChar(201) + "x", 1));
                llSay(7, "sw.egrave.vs.e.ci|" + (string)osStringStartsWith(llChar(233) + "x", "e", 1));
                llSay(7, "sw.markeda.vs.egrave.ci|" + (string)osStringStartsWith("a" + llChar(769) + "bc", llChar(233), 1));
                llSay(7, "sw.final.sigma.ci|" + (string)osStringStartsWith(llChar(962) + "B", llChar(963), 1));
                llSay(7, "sw.final.sigma.cs|" + (string)osStringStartsWith(llChar(962) + "B", llChar(963), 0));
                llSay(7, "sw.dottedI.ci|" + (string)osStringStartsWith(llChar(304) + "stanbul", "I", 1));
                llSay(7, "sw.longS.ci|" + (string)osStringStartsWith(llChar(383), "s", 1));
                llSay(7, "sw.sharpS.ci|" + (string)osStringStartsWith("a" + llChar(223), "ass", 1));
                llSay(7, "sw.sharpS.self.ci|" + (string)osStringStartsWith("a" + llChar(223), "a" + llChar(223), 1));
                llSay(7, "sw.circledA.ci|" + (string)osStringStartsWith(llChar(9398) + "x", "A", 1));
                llSay(7, "sw.fullwidthA.ci|" + (string)osStringStartsWith(llChar(65313) + "bc", "A", 1));
                llSay(7, "sw.fullwidth.self.cs|" + (string)osStringStartsWith(llChar(65313) + "bc", llChar(65313), 0));
                llSay(7, "sw.circled1.cs|" + (string)osStringStartsWith(llChar(9312) + "x", "1", 0));
                llSay(7, "sw.zwsp.value|" + (string)osStringStartsWith("abc", llChar(8203), 0));
                llSay(7, "sw.ligature.no.nfkd|" + (string)osStringStartsWith(llChar(64256) + "x", "fi", 0));
                llSay(7, "sw.reject.adlam|" + (string)osStringStartsWith("x" + llChar(125256), "x", 0));
                llSay(7, "sw.reject.skin|" + (string)osStringStartsWith("x" + llChar(127995), "x", 0));
                llSay(7, "sw.reject.mark|" + (string)osStringStartsWith("x" + llChar(769), "x", 0));
                llSay(7, "sw.reject.ligature|" + (string)osStringStartsWith("x" + llChar(64256), "x", 0));
                llSay(7, "ew.align.mark|" + (string)osStringEndsWith("x" + llChar(233) + "z", llChar(769) + "z", 0));
                llSay(7, "ew.align.mid|" + (string)osStringEndsWith("x" + llChar(233) + "z", llChar(233), 0));
                llSay(7, "ew.zwsp.value|" + (string)osStringEndsWith("zab", "ab" + llChar(8203), 0));

                // The two osStringIndexOf forms: the three-argument
                // whole-string search and the five-argument window under
                // the body's clamps. The plan's case: offset 0 and count 0
                // is a number here, because the body turns the count into
                // the remainder before the .NET call.
                llSay(7, "io.mid.cs|" + (string)osStringIndexOf("bacdb", "cd", 0));
                llSay(7, "io.mid.ci|" + (string)osStringIndexOf("bacDB", "DB", 1));
                llSay(7, "io.mid.cs.miss|" + (string)osStringIndexOf("bacDB", "DB", 0));
                llSay(7, "io.emptyvalue|" + (string)osStringIndexOf("abc", "", 0));
                llSay(7, "io.window.hit|" + (string)osStringIndexOf("abcabc", "bc", 1, 2, 0));
                llSay(7, "io.window.straddle|" + (string)osStringIndexOf("abcabc", "bc", 1, 1, 0));
                llSay(7, "io.window.negoffset|" + (string)osStringIndexOf("abcabc", "a", -1, 3, 0));
                llSay(7, "io.window.past|" + (string)osStringIndexOf("abc", "c", 5, 1, 0));
                llSay(7, "io.offset0.count0|" + (string)osStringIndexOf("abcabc", "b", 0, 0, 0));
                llSay(7, "io.window.clamped|" + (string)osStringIndexOf("abcabc", "c", 3, 10, 0));

                // The two osStringLastIndexOf forms. The window runs
                // backward from the offset, and the body's clamps decide
                // the rows the raw .NET call would answer differently.
                llSay(7, "li.mid.cs|" + (string)osStringLastIndexOf("bacdb", "b", 0));
                llSay(7, "li.mid.ci|" + (string)osStringLastIndexOf("bacDB", "DB", 1));
                llSay(7, "li.window.hit|" + (string)osStringLastIndexOf("bacdb", "a", 2, 3, 0));
                llSay(7, "li.window.clamped|" + (string)osStringLastIndexOf("bacdb", "a", 4, 5, 0));
                llSay(7, "li.emptyvalue|" + (string)osStringLastIndexOf("abc", "", 0));

                // osStringRemove: the plan's cases, offset 0 and count 0
                // (the count becomes the remainder, which is at least the
                // length, so the result is empty) and a middle offset; the
                // negative offset and the offset past the end with it.
                llSay(7, "rm.0.0|" + osStringRemove("abcdef", 0, 0));
                llSay(7, "rm.mid|" + osStringRemove("abcdef", 2, 2));
                llSay(7, "rm.neg|" + osStringRemove("abcdef", -1, 2));
                llSay(7, "rm.past|" + osStringRemove("abcdef", 99, 1));

                // osStringReplace: the plan's case, the empty old value
                // (the result is empty), a middle hit, the empty new value
                // (passed as null, which deletes) and a miss.
                llSay(7, "rp.emptyold|" + osStringReplace("abcabc", "", "x"));
                llSay(7, "rp.mid|" + osStringReplace("abcabc", "b", "B"));
                llSay(7, "rp.delete|" + osStringReplace("abcabc", "b", ""));
                llSay(7, "rp.miss|" + osStringReplace("abc", "z", "y"));

                // osStringSubString: the plan's cases. The two-argument
                // negative offset returns the whole string; the
                // three-argument negative offset with a shorter length
                // returns that prefix, and with the source's length
                // returns the whole string.
                llSay(7, "sb.2.neg|" + osStringSubString("abcdef", -1));
                llSay(7, "sb.2.mid|" + osStringSubString("abcdef", 2));
                llSay(7, "sb.2.past|" + osStringSubString("abcdef", 6));
                llSay(7, "sb.3.negprefix|" + osStringSubString("abcdef", -1, 3));
                llSay(7, "sb.3.negwhole|" + osStringSubString("abcdef", -1, 6));
                llSay(7, "sb.3.zeroeq|" + osStringSubString("abcdef", 0, 6));
                llSay(7, "sb.3.clamp|" + osStringSubString("abcdef", 4, 99));

                // iwReplaceString: the plan's cases. The pattern over 1024
                // with the empty replacement is still removed (the empty
                // check comes first). With a non-empty replacement the
                // original answers, but the original runs past the llSay
                // message cap, so the row confirms it by searching the
                // result for the original: osStringIndexOf answers 0 when
                // the result is the original and -1 when a replacement
                // overwrote the pattern. An over-long replacement answers
                // the original too.
                // Phlox's for-init is an expression, not a declaration
                // (grammar/LSL.g's exprStatement), so the loop variables
                // are declared before their for, the way json.lsl does.
                string pat = "";
                integer i;
                for (i = 0; i < 1025; i++)
                {
                    pat = pat + "p";
                }
                string longsrc = "a" + pat + "b";
                llSay(7, "ir.empty|" + iwReplaceString(longsrc, pat, ""));
                llSay(7, "ir.full|" + (string)osStringIndexOf(iwReplaceString(longsrc, pat, "Z"), longsrc, 0));
                string big = "";
                integer j;
                for (j = 0; j < 1025; j++)
                {
                    big = big + "y";
                }
                llSay(7, "ir.bigreplacement|" + iwReplaceString("abc", "b", big));

                // iwValidateURL: the plan's cases, https, ftp and a
                // relative string, with the rows the accept matrix turned
                // on (docs/found/Q346.md, rounds 7-9): the trim, the
                // userinfo, the IPv6 literal, the over-range port and the
                // missing double slash.
                llSay(7, "url.https|" + (string)iwValidateURL("https://example.com/x"));
                llSay(7, "url.http|" + (string)iwValidateURL("http://example.com"));
                llSay(7, "url.ftp|" + (string)iwValidateURL("ftp://example.com"));
                llSay(7, "url.relative|" + (string)iwValidateURL("/x/y"));
                llSay(7, "url.empty|" + (string)iwValidateURL(""));
                llSay(7, "url.trim|" + (string)iwValidateURL("  https://example.com  "));
                llSay(7, "url.userinfo|" + (string)iwValidateURL("https://u:p@example.com/"));
                llSay(7, "url.ipv6|" + (string)iwValidateURL("https://[::1]:8080/x"));
                llSay(7, "url.badport|" + (string)iwValidateURL("https://example.com:99999"));
                llSay(7, "url.noslash|" + (string)iwValidateURL("https:example.com"));

                llSay(7, "done|before-throw");
                // The kill: offset 0 and count 0 set the count to the whole
                // length, and the backward window would start before the
                // string. Phlox throws here, the script dies, and the error
                // is shouted on DEBUG_CHANNEL. Nothing says after this line.
                osStringLastIndexOf("abc", "c", 0, 0, 0);
            }
        }
        """;

    // The row's kill on its own small script, the way int-kill.txt records
    // Q336's: the say before, the five-argument osStringLastIndexOf whose
    // clamped-count window would start before the string (TB167), and the
    // "after" line that is never said. The cases section carries the same
    // kill as its last statement, but the region path's replay of it would
    // run past the start's 64-say outbox bound, so the kill gets its own
    // run with its own asset: the shout carries the asset key, the status
    // carries the termination reason, and the run queue is recorded.
    private const string PlainStringsKillScript = """
        // Q346 (P4.F1.12): the row's kill. The five-argument
        // osStringLastIndexOf with offset 0 and count 0 sets the count to
        // the whole length, and the backward window would start before the
        // string: Phlox throws here, the script dies, and the error is
        // shouted on DEBUG_CHANNEL. Nothing says after the throw.

        default {
            state_entry() {
                llSay(0, "before");
                integer i = osStringLastIndexOf("abc", "c", 0, 0, 0);
                llSay(0, "after|" + (string)i);
            }
        }
        """;

    // The master switch off (Q418's gate, the same AllowOSFunctions line
    // ossl.txt's disabled section turns). The four ungated helpers of
    // P4.F1.12 answer with the switch off; the gated osStringStartsWith
    // throws the master switch's error and TerminateWithError stops the
    // script, so the "after" line is never said.
    private const string PlainStringsDeniedScript = """
        // Q346 (P4.F1.12): the master switch off. The ungated helpers
        // answer; the gated osStringStartsWith stops the script and the
        // stop's shout on DEBUG_CHANNEL is recorded.

        default {
            state_entry() {
                llSay(0, "before");
                llSay(0, "remove|" + osStringRemove("abcdef", 1, 2));
                llSay(0, "replace|" + osStringReplace("abc", "b", "B"));
                llSay(0, "iwreplace|" + iwReplaceString("aXa", "X", "Y"));
                llSay(0, "url|" + (string)iwValidateURL("https://example.com"));
                integer sw = osStringStartsWith("abc", "ab", 0);
                llSay(0, "after|" + (string)sw);
            }
        }
        """;

    // ── The plain strings (P4.F1.12, Q346) ────────────────────────────────────

    private static string RunPlainStrings(string revision, bool yengine)
    {
        var sb = new StringBuilder();
        Line(sb, "pin " + revision);

        // ── cases: every answer, then the TB167 kill ──
        using (var h = new SchedulerHarness(cfg => cfg.AddConfig("Chat"), withYEngine: yengine))
        {
            RequireEngines(h, yengine);
            SceneHelpers.SetupSceneModules(h.Scene, h.Config, new ChatModule());
            Line(sb, "engine " + h.Engine.Name);
            UUID item = h.RezScript(PlainStringsCasesScript, PlainStringsCasesAsset, PlainStringsCasesItem);
            var tap = new EventTap(h, item);
            // The script ends in a throw: PhloxExecutionScheduler.
            // TerminateWithError sets RunState to Killed and shouts the
            // error on DEBUG_CHANNEL. Either signal ends the pump; the
            // shout is the one that carries the pin's exact wording, so it
            // is recorded like every other say.
            if (!tap.PumpUntil(
                    () => h.SaidOn.Any(s => s.Message.StartsWith("Script error:")) || h.RunStateOf(item) == "Killed",
                    Cap))
            {
                throw new InvalidOperationException("the plain-strings script did not reach its throw: " + h.Diagnose(item));
            }
            // A fixed window after the kill, so a line that comes late is recorded too.
            tap.PumpFor(TimeSpan.FromMilliseconds(200));
            if (h.RunStateOf(item) != "Killed")
                throw new InvalidOperationException("the plain-strings script woke: " + h.RunStateOf(item));

            Line(sb, "section cases");
            Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(PlainStringsCasesScript))));
            Line(sb, "asset " + PlainStringsCasesAsset + " item " + PlainStringsCasesItem);
            foreach (var (channel, message) in h.SaidOn)
                Line(sb, "said " + channel + " " + Hex(Encoding.UTF8.GetBytes(message)));
            Line(sb, "state " + h.RunStateOf(item));
            Line(sb, "queue " + (h.InterpreterFor(item) == null
                ? "(no interpreter)"
                : tap.Queue().Count.ToString(CultureInfo.InvariantCulture)));
        }

        // ── denied: the master switch off ──
        using (var h = new SchedulerHarness(cfg => cfg.AddConfig("OSSL").Set("AllowOSFunctions", "false"),
                   withYEngine: yengine))
        {
            RequireEngines(h, yengine);
            UUID item = h.RezScript(PlainStringsDeniedScript, PlainStringsDeniedAsset);
            var tap = new EventTap(h, item);
            if (!tap.PumpUntil(() => h.RunStateOf(item) == "Killed", Cap))
                throw new InvalidOperationException("the plain-strings denied script was not killed: " + h.Diagnose(item));
            tap.PumpFor(TimeSpan.FromMilliseconds(500));
            string status = h.StatusOf(item);
            if (!status.Contains("RunState=Killed") || !status.Contains("GeneralEnable=False"))
                throw new InvalidOperationException("the plain-strings denied script's status is " + status);
            bool onRunQueue = h.IsOnRunQueue(item);
            if (onRunQueue)
                throw new InvalidOperationException("the plain-strings denied script is still on the run queue");
            Line(sb, "section denied");
            Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(PlainStringsDeniedScript))));
            Line(sb, "asset " + PlainStringsDeniedAsset);
            foreach (var (channel, message) in h.SaidOn)
                Line(sb, "said " + channel + " " + Hex(Encoding.UTF8.GetBytes(message)));
            Line(sb, "status " + status);
            Line(sb, "on-run-queue " + (onRunQueue ? "true" : "false"));
        }

        // ── kill: the TB167 throw on its own run, the int-kill way ──
        using (var h = new SchedulerHarness(withYEngine: yengine))
        {
            RequireEngines(h, yengine);
            UUID item = h.RezScript(PlainStringsKillScript, PlainStringsKillAsset);
            var tap = new EventTap(h, item);
            if (!tap.PumpUntil(() => h.RunStateOf(item) == "Killed", Cap))
                throw new InvalidOperationException("the plain-strings kill script was not killed: " + h.Diagnose(item));
            // A fixed window after it, so chat that comes later is recorded too.
            tap.PumpFor(TimeSpan.FromMilliseconds(500));

            // The stop the pin records for the dead script: RunState Killed,
            // the GeneralEnable flag off, and the termination reason the
            // probed .NET 10 message the pin's five-argument
            // osStringLastIndexOf raises (TB167, docs/found/Q346.md).
            const string CountMessage =
                "Count must be positive and count must refer to a location within the string/array/collection. (Parameter 'count')";
            string status = h.StatusOf(item);
            if (!status.Contains("RunState=Killed") || !status.Contains("GeneralEnable=False") ||
                !status.Contains("terminated=" + CountMessage))
                throw new InvalidOperationException("the killed script's status is " + status);
            bool onRunQueue = h.IsOnRunQueue(item);
            if (onRunQueue)
                throw new InvalidOperationException("the plain-strings kill script is still on the run queue");

            // Exactly two lines of chat: the "before" say and the shout on
            // DEBUG_CHANNEL. "after" was never said - the script died before
            // it. The shout's wording is asserted whole, so a drift in the
            // probed message fails the run instead of landing in the file.
            if (h.SaidOn.Count != 2)
                throw new InvalidOperationException($"the kill run said {h.SaidOn.Count} lines, not two");
            var (firstChannel, firstMessage) = h.SaidOn[0];
            if (firstChannel != 0 || firstMessage != "before")
                throw new InvalidOperationException($"the first say is {firstChannel} {firstMessage}");
            var (shoutChannel, shoutMessage) = h.SaidOn[1];
            if (shoutChannel != global::Phlox.ScriptEngine.SlConst.DEBUG_CHANNEL)
                throw new InvalidOperationException("the kill shout is on channel " + shoutChannel);
            string expected =
                "Script error: Script " + PlainStringsKillAsset +
                " encountered a problem and was stopped: " + CountMessage;
            if (shoutMessage != expected)
                throw new InvalidOperationException("the kill shout is " + shoutMessage);

            Line(sb, "section kill");
            Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(PlainStringsKillScript))));
            Line(sb, "asset " + PlainStringsKillAsset);
            foreach (var (channel, message) in h.SaidOn)
                Line(sb, "said " + channel + " " + Hex(Encoding.UTF8.GetBytes(message)));
            Line(sb, "status " + status);
            Line(sb, "on-run-queue " + (onRunQueue ? "true" : "false"));
            Line(sb, "queue " + tap.Queue().Count.ToString(CultureInfo.InvariantCulture));
        }
        return sb.ToString();
    }
}