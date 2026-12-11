// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// base64.txt: the nine base64 and URL functions of P4.F1.8 (Q342) in one
// script with fixed asset and item ids: every say in order, the 300 ms each
// llXorBase64Strings wrote (the engine clock is frozen and stepped: still
// asleep at 299 ms, ran at 300, and every later wake the same, because a
// later ScriptSleep replaces an earlier one instead of adding to it), the
// state the script is left in, and the DEBUG_CHANNEL shout the pin's
// PhloxExecutionScheduler.TerminateWithError makes when the last statement
// (an llXorBase64StringsCorrect whose second payload decodes to "") throws.
// base64.lsl is the script.

namespace Ferroan.ScriptOracle;

internal static partial class Program
{
    private sealed class Base64Set : RecordingSet
    {
        public override string Name => "base64";

        public override string Record(string revision, bool yengine) => RunBase64(revision, yengine);

        public override IEnumerable<(string Name, string Text)> Inputs =>
            new[] { ("base64.lsl", Base64Script) };
    }

    // P4.F1.8 (Q342): the nine base64 and URL functions in one script.
    // Non-ASCII strings are built at run time with llChar, so the source
    // stays ASCII. Every result is one say on channel 7 as "label|value".
    // The llXorBase64Strings calls each park the script 300 ms; RunBase64
    // freezes the engine clock and steps it past each wake. The last
    // statement throws on purpose: Phlox kills the script there and shouts
    // the error on DEBUG_CHANNEL, and that shout is part of the recording.
    // The ids below pin the asset the kill shout names.
    private static readonly UUID Base64Asset = new("00000000-0000-0000-0000-000000007777");
    private static readonly UUID Base64Item = new("00000000-0000-0000-0000-000000008888");

    private const string Base64Script = """
        // Q342 (P4.F1.8): the nine base64 and URL functions of the
        // pure-function plan, recorded on the pin. Non-ASCII strings are
        // built at run time with llChar, so this source stays ASCII. Every
        // result is one say on channel 7 as "label|value". The
        // llXorBase64Strings calls each park the script 300 ms and the
        // harness steps the frozen clock past each wake. The last statement
        // throws on purpose.

        default {
            state_entry() {
                string emoji = llChar(128512);              // U+1F600, one surrogate pair
                string accented = llChar(233);              // e-acute, two UTF-8 bytes

                llSay(7, "enc.ascii|" + llStringToBase64("abcdef"));
                llSay(7, "enc.empty|" + llStringToBase64(""));
                llSay(7, "enc.uni|" + llStringToBase64(accented));
                llSay(7, "enc.pair|" + llStringToBase64(emoji));
                // The lone surrogate leaves through the pin's encoder as the
                // U+FFFD bytes: the same base64 a valid U+FFFD payload gets.
                llSay(7, "enc.lone|" + llStringToBase64(iwInt2Char(55296)));

                llSay(7, "dec.ascii|" + llBase64ToString("YWJjZGVm"));
                llSay(7, "dec.empty|" + llBase64ToString(""));
                llSay(7, "dec.uni|" + llBase64ToString("w6k="));
                llSay(7, "dec.pair|" + llBase64ToString("8J+YgA=="));

                // Bad payloads are "" with no shout. The strict decoder
                // skips four whitespace characters and needs the padding.
                llSay(7, "dec.bad.bang|" + llBase64ToString("!!!!"));
                llSay(7, "dec.bad.nopad|" + llBase64ToString("QQ"));
                llSay(7, "dec.bad.pad3|" + llBase64ToString("A==="));
                llSay(7, "dec.bad.midpad|" + llBase64ToString("AB=+"));
                llSay(7, "dec.ws.space|" + llBase64ToString(" YWJj "));
                llSay(7, "dec.ws.tab|" + llBase64ToString("YW\tJj\n"));
                // Each invalid byte leaves as its own "?", and a valid
                // U+FFFD in the payload is replaced too.
                llSay(7, "dec.fffd.byte|" + llBase64ToString("//8="));
                llSay(7, "dec.fffd.valid|" + llBase64ToString("77+9"));

                // The table form: always eight characters, the last two "=".
                llSay(7, "i2b.zero|" + llIntegerToBase64(0));
                llSay(7, "i2b.one|" + llIntegerToBase64(1));
                llSay(7, "i2b.neg|" + llIntegerToBase64(-1));
                llSay(7, "i2b.min|" + llIntegerToBase64(-2147483647 - 1));

                // The decode table: 0 for empty, for a negative digit and
                // for a string over eight; the partial value at "=" and at
                // a character at or above 128.
                llSay(7, "b2i.empty|" + (string)llBase64ToInteger(""));
                llSay(7, "b2i.star|" + (string)llBase64ToInteger("*"));
                llSay(7, "b2i.long|" + (string)llBase64ToInteger("AAAAAAAAA"));
                llSay(7, "b2i.eq|" + (string)llBase64ToInteger("AB=="));
                llSay(7, "b2i.eq2|" + (string)llBase64ToInteger("QQ=="));
                llSay(7, "b2i.hi|" + (string)llBase64ToInteger("AB" + llChar(200)));
                llSay(7, "b2i.hi0|" + (string)llBase64ToInteger(llChar(200)));
                llSay(7, "b2i.full|" + (string)llBase64ToInteger("YWJjZGVm"));

                // Escape keeps the unreserved set and escapes everything
                // else; the lone surrogate leaves as the U+FFFD bytes
                // .NET's encoder writes, escaped the same way.
                llSay(7, "esc.space|" + llEscapeURL(" "));
                llSay(7, "esc.words|" + llEscapeURL("a b"));
                llSay(7, "esc.uni|" + llEscapeURL(accented));
                llSay(7, "esc.lone|" + llEscapeURL(iwInt2Char(55296)));
                llSay(7, "esc.set|" + llEscapeURL("-_.~!"));
                llSay(7, "esc.sym|" + llEscapeURL("/:?&=+"));

                // Unescape on .NET 10: a bad "%" sequence comes back
                // unchanged and the script keeps running after it.
                llSay(7, "unesc.bad|" + llUnescapeURL("a%zzb%"));
                llSay(7, "unesc.keep|" + llUnescapeURL("100%"));
                llSay(7, "unesc.sp|" + llUnescapeURL("a%20b"));
                llSay(7, "unesc.uni|" + llUnescapeURL("%C3%A9"));
                llSay(7, "unesc.ff|" + llUnescapeURL("%FF"));
                llSay(7, "unesc.plus|" + llUnescapeURL("a+b"));
                // The review's probe: an undecodable byte leaves with the
                // spelling the script wrote, while the adjacent valid escape
                // decodes.
                llSay(7, "unesc.spelling|" + llUnescapeURL("%aF%65"));
                llSay(7, "unesc.spelling2|" + llUnescapeURL("%65%aF"));
                llSay(7, "unesc.spelling3|" + llUnescapeURL("%c3"));

                // The no-sleep xors: the same inputs on both Correct forms.
                llSay(7, "cor.two|" + llXorBase64StringsCorrect("YWJj", "YWJk"));
                llSay(7, "cor.empty1|" + llXorBase64StringsCorrect("", "zz"));
                llSay(7, "cor.empty2|" + llXorBase64StringsCorrect("YWJj", ""));
                // llChar refuses the surrogate code point (its
                // ConvertFromUtf32 throws into the catch), so the second
                // payload is "" and the Correct form returns the first.
                llSay(7, "cor.surro|" + llXorBase64StringsCorrect(llStringToBase64(llChar(256)), llStringToBase64(llChar(55552))));
                // The payloads decode to U+8000 and U+5900; their XOR is
                // the unpaired U+D900, which the result string holds, and
                // the Correct form's llStringToBase64 ending encodes it
                // through the lossy UTF-8 encoder as the U+FFFD bytes.
                llSay(7, "cor.xorsurr|" + llXorBase64StringsCorrect("6ICA", "5aSA"));
                llSay(7, "new.two|" + llXorBase64("YWJj", "YWJk"));
                llSay(7, "new.empty1|" + llXorBase64("", "zz"));
                llSay(7, "new.empty2|" + llXorBase64("zz", ""));
                llSay(7, "new.bad|" + llXorBase64("!!!!", "YWJj"));

                // The sleeping call: each llXorBase64Strings parks the
                // script 300 ms before its body, and the harness records
                // the wake at each step of the frozen clock.
                llSay(7, "sleep.start|begin");
                string x1 = llXorBase64Strings(llStringToBase64("abc"), llStringToBase64("abd"));
                llSay(7, "sleep.two|" + x1);
                string x2 = llXorBase64Strings("", "zz");
                llSay(7, "sleep.empty1|" + x2);
                string x3 = llXorBase64Strings("zz", "");
                llSay(7, "sleep.empty2|" + x3);
                // The review's probe: the repair strip is the
                // culture-sensitive EndsWith("="), so the soft hyphen in the
                // key is skipped and the padding it uncovers comes off.
                string x4 = llXorBase64Strings("YQ==", "YQ=" + llChar(173) + "=");
                llSay(7, "sleep.repair|" + x4);
                // The review's second probe: the key ends with the
                // supplementary ignorable (U+1D189) above the padding. The
                // pin's loop takes one unit off per test, so the pair's low
                // unit comes off and the lone high surrogate stops it; the
                // payload then fails validation and the call returns "".
                string x5 = llXorBase64Strings("YQ==", "YQ=" + llChar(119177));
                llSay(7, "sleep.repair.pair|" + x5);
                llSay(7, "sleep.end|done");

                llSay(7, "done|before-throw");
                // The kill: a valid first payload and a non-empty second
                // payload that decodes to "". Phlox reads src2[0] of the
                // empty string, throws IndexOutOfRangeException, and the
                // scheduler kills the script here. Nothing says after this.
                llXorBase64StringsCorrect(llStringToBase64("abc"), "!!!!");
            }
        }
        """;

    // ── The base64 and URL cases (P4.F1.8, Q342) ──────────────────────────────

    private static string RunBase64(string revision, bool yengine)
    {
        using var h = new SchedulerHarness(
            cfg =>
            {
                cfg.AddConfig("Chat");
                // The frozen clock below needs the say throttle off: llSay's
                // 15 ms ChatSleep would park the script at the first say, and
                // the wake this run records would be the throttle's, not the
                // function's. The content and the order of the says do not
                // depend on it.
                cfg.Configs["InWorldz.Phlox"].Set("ChatThrottle", "false");
            },
            withYEngine: yengine);
        RequireEngines(h, yengine);
        SceneHelpers.SetupSceneModules(h.Scene, h.Config, new ChatModule());

        // Load an idle script on the real clock first, then freeze the
        // engine clock so the sleep a call writes reads exactly as
        // NextWakeup - now (Clock.SetSourceForTesting, the pin's own seam;
        // the golden codec tests freeze it the same way).
        UUID idle = h.RezScript("default { state_entry() { } }");
        if (!h.PumpUntil(() => h.RunStateOf(idle) == "Waiting", TimeSpan.FromSeconds(30)))
            throw new InvalidOperationException("the idle script never loaded: " + h.Diagnose(idle));
        ulong now = (ulong)Environment.TickCount64;
        bool frozen = false;
        InWorldz.Phlox.Util.Clock.SetSourceForTesting(() => frozen ? now : (ulong)Environment.TickCount64);
        // The freeze starts here: from now on every Clock.Now read is the
        // `now` above until a phase steps it, and the finally restores the
        // real source. Before the flip the idle script loaded on the real
        // clock, so the load pipeline is warm and nothing in it is timed.
        frozen = true;
        try
        {
            string source = Base64Script;
            UUID item = h.RezScript(source, Base64Asset, Base64Item);
            RuntimeState State() => h.InterpreterFor(item) is Interpreter interp ? interp.ScriptState : null;
            int Says7() => h.SaidOn.Count(s => s.Channel == 7);
            bool Shouted() => h.SaidOn.Any(s => s.Message.StartsWith("Script error:"));
            long SleepOf()
            {
                RuntimeState st = State();
                return st == null ? -1 : (long)st.NextWakeup - (long)now;
            }

            // Phase 1: the handler runs its says and parks at the first
            // llXorBase64Strings call. ScriptSleep is the call's first
            // statement, so the park happens after the call's own instruction
            // and before the say of its result.
            if (!h.PumpUntil(() => State() is { RunState: RuntimeState.Status.Sleeping }, Cap))
                throw new InvalidOperationException("the base64 script never slept: " + h.Diagnose(item));
            int before = Says7();
            long sleep1 = SleepOf();
            if (sleep1 != 300)
                throw new InvalidOperationException($"the first sleep is {sleep1} ms, not the 300 the plan records");

            // Phase 2: 299 ms is not the wake. A fixed window that proves
            // something did NOT happen stays a fixed window.
            now += 299;
            h.PumpExeFor(TimeSpan.FromMilliseconds(50));
            if (State() is not { RunState: RuntimeState.Status.Sleeping })
                throw new InvalidOperationException("the script woke before 300 ms");

            // Phase 3: the wake at 300 ms runs the handler to the next sleep.
            // Each step advances the frozen clock by the sleep the call just
            // wrote, so a later sleep replacing an earlier one (ScriptSleep
            // does not add) keeps the wake at exactly 300 ms.
            now += 1;
            if (!h.PumpUntil(
                    () => Says7() >= before + 1
                        && State() is { RunState: RuntimeState.Status.Sleeping } st
                        && st.NextWakeup >= now + 300,
                    Cap))
                throw new InvalidOperationException("the script did not wake at 300 ms: " + h.Diagnose(item));
            long sleep2 = SleepOf();
            if (sleep2 != 300)
                throw new InvalidOperationException($"the second sleep is {sleep2} ms, not 300");

            // Phase 4: the same step for the third call.
            now += 300;
            if (!h.PumpUntil(
                    () => Says7() >= before + 2
                        && State() is { RunState: RuntimeState.Status.Sleeping } st
                        && st.NextWakeup >= now + 300,
                    Cap))
                throw new InvalidOperationException("the script did not wake at the third sleep: " + h.Diagnose(item));
            long sleep3 = SleepOf();
            if (sleep3 != 300)
                throw new InvalidOperationException($"the third sleep is {sleep3} ms, not 300");

            // Phase 5: the same step for the fourth call — the review's
            // repair case, whose key parks like every other sleep call.
            now += 300;
            if (!h.PumpUntil(
                    () => Says7() >= before + 3
                        && State() is { RunState: RuntimeState.Status.Sleeping } st
                        && st.NextWakeup >= now + 300,
                    Cap))
                throw new InvalidOperationException("the script did not wake at the fourth sleep: " + h.Diagnose(item));
            long sleep4 = SleepOf();
            if (sleep4 != 300)
                throw new InvalidOperationException($"the fourth sleep is {sleep4} ms, not 300");

            // Phase 6: the same step for the fifth call — the review's
            // pair-above-the-padding case, which sleeps like every other.
            now += 300;
            if (!h.PumpUntil(
                    () => Says7() >= before + 4
                        && State() is { RunState: RuntimeState.Status.Sleeping } st
                        && st.NextWakeup >= now + 300,
                    Cap))
                throw new InvalidOperationException("the script did not wake at the fifth sleep: " + h.Diagnose(item));
            long sleep5 = SleepOf();
            if (sleep5 != 300)
                throw new InvalidOperationException($"the fifth sleep is {sleep5} ms, not 300");

            // Phase 7: the last wake runs the remaining says and the kill.
            // PhloxExecutionScheduler.TerminateWithError sets RunState to
            // Killed and shouts the error on DEBUG_CHANNEL; either signal
            // ends the pump, and the shout is recorded like every other say.
            now += 300;
            if (!h.PumpUntil(() => Shouted() || State() is { RunState: RuntimeState.Status.Killed }, Cap))
                throw new InvalidOperationException("the base64 script did not reach its throw: " + h.Diagnose(item));
            // A fixed window after the kill, so a line that comes late is
            // recorded too.
            h.PumpFor(TimeSpan.FromMilliseconds(200));

            var sb = new StringBuilder();
            Line(sb, "pin " + revision);
            Line(sb, "engine " + h.Engine.Name);
            Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(source))));
            Line(sb, "asset " + Base64Asset + " item " + Base64Item);
            foreach (var (channel, message) in h.SaidOn)
                Line(sb, "said " + channel + " " + Hex(Encoding.UTF8.GetBytes(message)));
            Line(sb, "sleep " + sleep1.ToString(CultureInfo.InvariantCulture));
            Line(sb, "wake299 asleep");
            Line(sb, "wake300 ran");
            Line(sb, "sleep " + sleep2.ToString(CultureInfo.InvariantCulture));
            Line(sb, "wake300 ran");
            Line(sb, "sleep " + sleep3.ToString(CultureInfo.InvariantCulture));
            Line(sb, "wake300 ran");
            Line(sb, "sleep " + sleep4.ToString(CultureInfo.InvariantCulture));
            Line(sb, "wake300 ran");
            Line(sb, "sleep " + sleep5.ToString(CultureInfo.InvariantCulture));
            Line(sb, "wake300 ran");
            Line(sb, "state " + h.RunStateOf(item));
            return sb.ToString();
        }
        finally
        {
            frozen = false;
            InWorldz.Phlox.Util.Clock.SetSourceForTesting(null);
        }
    }
}
