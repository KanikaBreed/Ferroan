// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// formatstrings.txt: P4.F1.13b's recording (Q348), ten sections over the
// seven inputs.
// "os-result" and "iw-result" are script-driven runs of the two format-string
// functions, one say per case on channel 0 as `label|value`, on a frozen
// engine clock with the chat throttle off, so no case sleeps and every result
// is recorded verbatim. "os-bad", "os-bad2" and "os-disabled" are the kills:
// a bad composite format (an index past the argument list, an unclosed item)
// and the OSSL gate's per-function refusal each throw, and the pin's
// TerminateWithError stops the script with the shout on DEBUG_CHANNEL.
// "iw-over" is the pin's own over-limit path: a result past 32768 UTF-16 code
// units shouts `LSL Runtime Error: Return value from iwFormatString is greater
// than 64kb` on DEBUG_CHANNEL, answers "" and the script goes on.
// "iw-throttle-advanced", "-off", "-frozen" and "-over" are four direct calls
// on the pinned API with the harness clock injected
// (InWorldz.Phlox.Util.Clock.SetSourceForTesting): the throttle on with the clock
// advancing during a replacement (the 100 ms ScriptSleep), the throttle off
// (no sleep), the throttle on with the clock frozen (no sleep), and the
// over-limit path with the throttle on and the clock advancing, where the
// ChatSleep's 15 ms replaces the 100 ms already written (the recorded wake is
// 15). A direct call runs the pin's own method on the harness thread with no
// SyscallContext, so ScriptSleep writes the script's NextWakeup (the pin's
// LSLSystemAPI.cs 241-250) and the recording reads it back off the state.
// The .lsl inputs are the seven scripts, from the same constants. The Rust
// compare in crates/ferroan-scripting/tests/format_strings.rs replays the
// sections: the says, the kills, the shout and every wake against this file.

namespace Ferroan.ScriptOracle;

internal static partial class Program
{
    private sealed class FormatStringsSet : RecordingSet
    {
        public override string Name => "formatstrings";

        public override string Record(string revision, bool yengine) => RunFormatStrings(revision, yengine);

        public override IEnumerable<(string Name, string Text)> Inputs =>
            new[]
            {
                ("formatstrings-os.lsl", OsResultScript),
                ("formatstrings-os-bad.lsl", OsBadIndexScript),
                ("formatstrings-os-bad2.lsl", OsBadUnclosedScript),
                ("formatstrings-os-disabled.lsl", OsDisabledScript),
                ("formatstrings-iw.lsl", IwResultScript),
                ("formatstrings-iw-over.lsl", IwOverScript),
                ("formatstrings-throttle.lsl", ThrottleScript),
            };
    }

    // The assets the three kill runs rez with (Q348), for the same reason as
    // KillAsset: the stop's shout carries the asset key.
    private static readonly UUID OsBadIndexAsset = new("00000000-0000-0000-0000-000000003481");
    private static readonly UUID OsBadUnclosedAsset = new("00000000-0000-0000-0000-000000003482");
    private static readonly UUID OsDisabledAsset = new("00000000-0000-0000-0000-000000003483");

    // The frozen clock's base for every section (ms). The value itself is
    // never recorded; the deltas are.
    private const ulong FrozenBase = 1_000_000;

    // ── The scripts ──────────────────────────────────────────────────────────

    // osFormatString (LSLSystemAPI.cs 12324-12327): string.Format under the
    // run's en-US culture. A float element uses the .NET text, not six LSL
    // digits; the alignment and the specifier cases are the composite-format
    // port's subset; the vector, rotation and key elements reach string.Format
    // as the object the pin's list holds (a key is a string in Phlox's lists,
    // LSLSystemAPI.cs 16128-16129).
    private const string OsResultScript =
        "default\n{\n    state_entry()\n    {\n"
        + "        float third = 1.0 / 3.0;\n"
        + "        llSay(0, \"plain|\" + osFormatString(\"value: {0}\", [\"hello\"]));\n"
        + "        llSay(0, \"swap|\" + osFormatString(\"{1} before {0}\", [\"a\", \"b\"]));\n"
        + "        llSay(0, \"int|\" + osFormatString(\"{0}\", [42]));\n"
        + "        llSay(0, \"int-neg|\" + osFormatString(\"n{0}\", [-7]));\n"
        + "        llSay(0, \"float|\" + osFormatString(\"{0}\", [0.1]));\n"
        + "        llSay(0, \"float-third|\" + osFormatString(\"{0}\", [third]));\n"
        + "        llSay(0, \"float-wide|\" + osFormatString(\"{0}\", [1234.5677]));\n"
        + "        llSay(0, \"float-f2|\" + osFormatString(\"{0:F2}\", [2.5]));\n"
        + "        llSay(0, \"float-custom|\" + osFormatString(\"{0:0.000}\", [1.5]));\n"
        + "        llSay(0, \"align|\" + osFormatString(\"{0,8}|{0,-8}\", [12]));\n"
        + "        llSay(0, \"hex|\" + osFormatString(\"{0:X}|{0:X4}\", [255]));\n"
        + "        llSay(0, \"escapes|\" + osFormatString(\"{{not a hole}} {0}\", [\"x\"]));\n"
        + "        llSay(0, \"str-spec|\" + osFormatString(\"{0:F2}\", [\"abc\"]));\n"
        + "        llSay(0, \"empty-spec|\" + osFormatString(\"{0:}\", [5]));\n"
        + "        llSay(0, \"vector|\" + osFormatString(\"{0}\", [<1.5, 2, 3>]));\n"
        + "        llSay(0, \"rotation|\" + osFormatString(\"{0}\", [ZERO_ROTATION]));\n"
        + "        llSay(0, \"key|\" + osFormatString(\"{0}\", [(key)\"34881111-2222-3333-4444-555555555555\"]));\n"
        + "        llSay(0, \"mixed|\" + osFormatString(\"{2}|{0}:{1}|{2}\", [\"s\", 7, 2.5]));\n"
        + "        llSay(0, \"noholes|\" + osFormatString(\"plain text\", [\"unused\"]));\n"
        + "        llSay(0, \"done\");\n"
        + "    }\n}\n";

    // The index past the argument list: string.Format's FormatException, the
    // pin's IndexOutOfRange message, and the script dies.
    private const string OsBadIndexScript =
        "default\n{\n    state_entry()\n    {\n"
        + "        llSay(0, \"before\");\n"
        + "        string s = osFormatString(\"{9}\", [\"a\"]);\n"
        + "        llSay(0, \"after \" + s);\n"
        + "    }\n}\n";

    // The unclosed format item: the parse's FormatException, and the script
    // dies. The two bad formats fail at different points of the port, so the
    // recording carries both messages.
    private const string OsBadUnclosedScript =
        "default\n{\n    state_entry()\n    {\n"
        + "        llSay(0, \"before\");\n"
        + "        string s = osFormatString(\"{0\", [\"a\"]);\n"
        + "        llSay(0, \"after \" + s);\n"
        + "    }\n}\n";

    // The gate's per-function refusal: [OSSL] Allow_osFormatString = false
    // leaves the function disabled in region configuration (OsslGate.cs
    // 150-155, control 0), and the kill carries that text.
    private const string OsDisabledScript =
        "default\n{\n    state_entry()\n    {\n"
        + "        llSay(0, \"before\");\n"
        + "        string s = osFormatString(\"hi {0}\", [\"x\"]);\n"
        + "        llSay(0, \"after \" + s);\n"
        + "    }\n}\n";

    // iwFormatString (LSLSystemAPI.cs 15733-15766): the {i} replacement walk.
    // The cut cases build their values at run time: 1024 and 1025 ASCII
    // characters, and 1022 characters plus an astral pair plus one, whose
    // 1023rd UTF-16 unit is the pair's high half — the pin cuts at the unit
    // (Substring(0, 1023)) and the orphan reaches the VM as the replacement
    // character. The sampled windows carry the boundary either way a wrong
    // cut would land it.
    private const string IwResultScript =
        "default\n{\n    state_entry()\n    {\n"
        + "        llSay(0, \"plain|\" + iwFormatString(\"{0}|{1}\", [\"a\", \"b\"]));\n"
        + "        llSay(0, \"repeat|\" + iwFormatString(\"{0}-{0}\", [\"x\"]));\n"
        + "        llSay(0, \"empty-value|\" + iwFormatString(\"{0}|{1}\", [\"\", \"b\"]));\n"
        + "        llSay(0, \"missing|\" + iwFormatString(\"{1}\", [\"a\"]));\n"
        + "        llSay(0, \"extra-values|\" + iwFormatString(\"{0}\", [\"a\", \"b\"]));\n"
        + "        llSay(0, \"no-hole|\" + iwFormatString(\"text\", [\"a\"]));\n"
        + "        llSay(0, \"empty-format|\" + iwFormatString(\"\", [\"a\"]));\n"
        + "        llSay(0, \"empty-values|\" + iwFormatString(\"{0}\", []));\n"
        + "        integer i = 0;\n"
        + "        string v1024 = \"\";\n"
        + "        string v1025 = \"\";\n"
        + "        string vAstral = \"\";\n"
        + "        for (i = 0; i < 512; i++)\n"
        + "        {\n"
        + "            v1024 += \"ab\";\n"
        + "            v1025 += \"ab\";\n"
        + "            if (i < 511) vAstral += \"ab\";\n"
        + "        }\n"
        + "        v1025 += \"z\";\n"
        + "        vAstral += llChar(128512);\n"
        + "        vAstral += \"x\";\n"
        + "        string cut = iwFormatString(\"{0}\", [v1024]);\n"
        + "        llSay(0, \"cut1024|\" + (string)llStringLength(cut)\n"
        + "            + \"|\" + llGetSubString(cut, 1018, 1023) + \"|\" + llGetSubString(cut, -2, -1));\n"
        + "        string cut2 = iwFormatString(\"{0}\", [v1025]);\n"
        + "        llSay(0, \"cut1025|\" + (string)llStringLength(cut2)\n"
        + "            + \"|\" + llGetSubString(cut2, 1018, 1024) + \"|\" + llGetSubString(cut2, -2, -1));\n"
        + "        string astral = iwFormatString(\"{0}\", [vAstral]);\n"
        + "        llSay(0, \"astral|\" + (string)llStringLength(astral)\n"
        + "            + \"|\" + llGetSubString(astral, 1020, 1027));\n"
        + "        llSay(0, \"done\");\n"
        + "    }\n}\n";

    // The over-limit path: 33 values of 1023 characters behind 33 holes. The
    // 33rd replacement passes 32768 units, the shout goes on DEBUG_CHANNEL,
    // the call answers "" and the script says so and goes on. With the chat
    // throttle off this section's walk sleeps nowhere (the frozen clock keeps
    // the throttle's 100 ms out of it); the direct-call section records the
    // 15 ms that replaces the 100 ms when the throttle and the chat are on.
    // The loop variables are declared beside the other locals: the pin's LSL
    // grammar refuses `for (integer i = 0; ...)` (the compiler probe in
    // docs/found/Q348.md).
    private const string IwOverScript =
        "default\n{\n    state_entry()\n    {\n"
        + "        llSay(0, \"over-before\");\n"
        + "        integer i = 0;\n"
        + "        string v = \"\";\n"
        + "        for (i = 0; i < 1023; i++) v += \"a\";\n"
        + "        string f = \"\";\n"
        + "        list vals = [];\n"
        + "        for (i = 0; i < 33; i++)\n"
        + "        {\n"
        + "            f += \"{\" + (string)i + \"}\";\n"
        + "            vals = vals + [v];\n"
        + "        }\n"
        + "        string r = iwFormatString(f, vals);\n"
        + "        llSay(0, \"over-after|\" + (string)llStringLength(r));\n"
        + "    }\n}\n";

    // The direct-call section's script: it says nothing, so pumping it to
    // Waiting needs no chat-throttle setting, and the call under record is
    // the harness's own.
    private const string ThrottleScript =
        "default\n{\n    state_entry()\n    {\n    }\n}\n";

    // ── The run ──────────────────────────────────────────────────────────────

    private static string RunFormatStrings(string revision, bool yengine)
    {
        var sb = new StringBuilder();
        Line(sb, "pin " + revision);
        // The engine the sections recorded on, the name the harness exposes
        // (PhloxEngine.Name is PhloxEngineHeader.PhloxName, a constant).
        Line(sb, "engine " + PhloxEngineHeader.PhloxName);
        RunOsResult(sb, yengine);
        RunOsKill(sb, yengine, OsBadIndexScript, OsBadIndexAsset, "os-bad");
        RunOsKill(sb, yengine, OsBadUnclosedScript, OsBadUnclosedAsset, "os-bad2");
        RunOsDisabled(sb, yengine);
        RunIwResult(sb, yengine);
        RunIwOver(sb, yengine);
        RunIwThrottle(sb, yengine);
        return sb.ToString();
    }

    // One script-driven run on a frozen clock with the chat throttle off:
    // rez, pump to the settled state, assert the shape, write the section.
    private static void RunScriptSection(
        StringBuilder sb, bool yengine, string name, string script, UUID? asset,
        string settleState, int expectedSays, Action<SchedulerHarness, UUID> assert)
    {
        using var h = NewHarness(yengine, chatThrottleOff: true);
        UUID item = asset is { } id ? h.RezScript(script, id) : h.RezScript(script);
        var tap = new EventTap(h, item);
        ulong now = FrozenBase;
        InWorldz.Phlox.Util.Clock.SetSourceForTesting(() => now);
        try
        {
            if (!tap.PumpUntil(() => h.RunStateOf(item) == settleState, Cap))
                throw new InvalidOperationException($"{name} did not reach {settleState}: " + h.Diagnose(item));
            // A fixed window after it, so chat that comes later is recorded too.
            tap.PumpFor(TimeSpan.FromMilliseconds(500));
            assert(h, item);
            Line(sb, "section " + name);
            Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(script))));
            if (asset is { } assetId) Line(sb, "asset " + assetId);
            foreach (var (channel, message) in h.SaidOn)
                Line(sb, "said " + channel + " " + Hex(Encoding.UTF8.GetBytes(message)));
            Line(sb, "run-state " + h.RunStateOf(item));
            Line(sb, "queue " + tap.Queue().Count);
        }
        finally
        {
            InWorldz.Phlox.Util.Clock.SetSourceForTesting(null);
        }
    }

    private static SchedulerHarness NewHarness(bool yengine, bool chatThrottleOff) =>
        new(
            cfg =>
            {
                if (chatThrottleOff)
                {
                    // llSay's 15 ms pause would put the script to sleep on a
                    // clock that never wakes it (the reset run's reason).
                    cfg.Configs["InWorldz.Phlox"].Set("ChatThrottle", "false");
                }
            },
            withYEngine: yengine);

    private static void RunOsResult(StringBuilder sb, bool yengine) =>
        RunScriptSection(sb, yengine, "os-result", OsResultScript, null, "Waiting", 20,
            (h, _) =>
            {
                if (h.SaidOn.Count != 20)
                    throw new InvalidOperationException($"the os-result run said {h.SaidOn.Count} lines, not 20");
                var (channel, last) = h.SaidOn[^1];
                if (channel != 0 || last != "done")
                    throw new InvalidOperationException("the os-result run did not end with done: " + last);
            });

    private static void RunIwResult(StringBuilder sb, bool yengine) =>
        RunScriptSection(sb, yengine, "iw-result", IwResultScript, null, "Waiting", 12,
            (h, _) =>
            {
                if (h.SaidOn.Count != 12)
                    throw new InvalidOperationException($"the iw-result run said {h.SaidOn.Count} lines, not 12");
                var (channel, last) = h.SaidOn[^1];
                if (channel != 0 || last != "done")
                    throw new InvalidOperationException("the iw-result run did not end with done: " + last);
            });

    private static void RunOsKill(StringBuilder sb, bool yengine, string script, UUID asset, string name)
    {
        using var h = NewHarness(yengine, chatThrottleOff: true);
        UUID item = h.RezScript(script, asset);
        var tap = new EventTap(h, item);
        ulong now = FrozenBase;
        InWorldz.Phlox.Util.Clock.SetSourceForTesting(() => now);
        try
        {
            if (!tap.PumpUntil(() => h.RunStateOf(item) == "Killed", Cap))
                throw new InvalidOperationException($"{name} was not killed: " + h.Diagnose(item));
            tap.PumpFor(TimeSpan.FromMilliseconds(500));
            string status = h.StatusOf(item);
            if (!status.Contains("RunState=Killed") || !status.Contains("GeneralEnable=False") ||
                !status.Contains("terminated="))
                throw new InvalidOperationException($"the killed script's status is {status}");
            if (h.IsOnRunQueue(item))
                throw new InvalidOperationException($"the killed script is still on the run queue");
            if (h.SaidOn.Count != 2)
                throw new InvalidOperationException($"{name} said {h.SaidOn.Count} lines, not two");
            var (firstChannel, firstMessage) = h.SaidOn[0];
            if (firstChannel != 0 || firstMessage != "before")
                throw new InvalidOperationException($"the first say is {firstChannel} {firstMessage}");
            var (shoutChannel, shoutMessage) = h.SaidOn[1];
            if (shoutChannel != global::Phlox.ScriptEngine.SlConst.DEBUG_CHANNEL)
                throw new InvalidOperationException($"{name}'s shout is on channel {shoutChannel}");
            if (!shoutMessage.StartsWith("Script error: Script " + asset +
                                          " encountered a problem and was stopped: ", StringComparison.Ordinal))
                throw new InvalidOperationException($"{name}'s shout is " + shoutMessage);

            Line(sb, "section " + name);
            Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(script))));
            Line(sb, "asset " + asset);
            foreach (var (channel, message) in h.SaidOn)
                Line(sb, "said " + channel + " " + Hex(Encoding.UTF8.GetBytes(message)));
            Line(sb, "status " + status);
            Line(sb, "on-run-queue false");
            Line(sb, "queue " + tap.Queue().Count);
        }
        finally
        {
            InWorldz.Phlox.Util.Clock.SetSourceForTesting(null);
        }
    }

    private static void RunOsDisabled(StringBuilder sb, bool yengine)
    {
        using var h = new SchedulerHarness(
            cfg =>
            {
                cfg.Configs["InWorldz.Phlox"].Set("ChatThrottle", "false");
                cfg.AddConfig("OSSL").Set("Allow_osFormatString", "false");
            },
            withYEngine: yengine);
        UUID item = h.RezScript(OsDisabledScript, OsDisabledAsset);
        var tap = new EventTap(h, item);
        ulong now = FrozenBase;
        InWorldz.Phlox.Util.Clock.SetSourceForTesting(() => now);
        try
        {
            if (!tap.PumpUntil(() => h.RunStateOf(item) == "Killed", Cap))
                throw new InvalidOperationException("os-disabled was not killed: " + h.Diagnose(item));
            tap.PumpFor(TimeSpan.FromMilliseconds(500));
            string status = h.StatusOf(item);
            if (!status.Contains("RunState=Killed") || !status.Contains("GeneralEnable=False"))
                throw new InvalidOperationException("the disabled script's status is " + status);
            if (h.IsOnRunQueue(item))
                throw new InvalidOperationException("the disabled script is still on the run queue");
            if (h.SaidOn.Count != 2)
                throw new InvalidOperationException($"os-disabled said {h.SaidOn.Count} lines, not two");
            var (shoutChannel, shoutMessage) = h.SaidOn[1];
            string expected =
                "Script error: Script " + OsDisabledAsset +
                " encountered a problem and was stopped: OSSL Permission Error: osFormatString disabled in region configuration";
            if (shoutChannel != global::Phlox.ScriptEngine.SlConst.DEBUG_CHANNEL || shoutMessage != expected)
                throw new InvalidOperationException("os-disabled's shout is " + shoutChannel + " " + shoutMessage);

            Line(sb, "section os-disabled");
            Line(sb, "config Allow_osFormatString=false");
            Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(OsDisabledScript))));
            Line(sb, "asset " + OsDisabledAsset);
            foreach (var (channel, message) in h.SaidOn)
                Line(sb, "said " + channel + " " + Hex(Encoding.UTF8.GetBytes(message)));
            Line(sb, "status " + status);
            Line(sb, "on-run-queue false");
            Line(sb, "queue " + tap.Queue().Count);
        }
        finally
        {
            InWorldz.Phlox.Util.Clock.SetSourceForTesting(null);
        }
    }

    private static void RunIwOver(StringBuilder sb, bool yengine) =>
        RunScriptSection(sb, yengine, "iw-over", IwOverScript, null, "Waiting", 3,
            (h, _) =>
            {
                if (h.SaidOn.Count != 3)
                    throw new InvalidOperationException($"iw-over said {h.SaidOn.Count} lines, not three");
                var (shoutChannel, shoutMessage) = h.SaidOn[1];
                string expected =
                    "Script error: LSL Runtime Error: Return value from iwFormatString is greater than 64kb";
                if (shoutChannel != global::Phlox.ScriptEngine.SlConst.DEBUG_CHANNEL || shoutMessage != expected)
                    throw new InvalidOperationException("iw-over's shout is " + shoutChannel + " " + shoutMessage);
                var (channel, last) = h.SaidOn[2];
                if (channel != 0 || last != "over-after|0")
                    throw new InvalidOperationException("iw-over's last say is " + last);
            });

    // ── The direct-call throttle sections ────────────────────────────────────

    // One direct call on a rezzed, settled script with the harness clock
    // injected. `advancing` moves the clock by one millisecond per read, so
    // the pin's time2 > time1 holds and ScriptSleep's own Clock.Now read is
    // the last one the closure served: the wake is NextWakeup minus that
    // value, exactly the sleep the call wrote. The state is read before the
    // clock is restored, so nothing moves under the recording.
    private static string DirectCall(
        SchedulerHarness h, UUID item, string format, LSLList values, bool advancing,
        out string runState, out ulong wake)
    {
        ulong now = FrozenBase;
        ulong last = FrozenBase;
        runState = h.RunStateOf(item);
        if (runState != "Waiting")
            throw new InvalidOperationException("the direct-call script is not settled: " + runState);
        InWorldz.Phlox.Util.Clock.SetSourceForTesting(
            advancing
                ? () => { now += 1; last = now; return now; }
                : () => { last = now; return now; });
        string result;
        try
        {
            var api = h.ApiFor(item);
            if (api == null)
                throw new InvalidOperationException("the item has no loaded API");
            result = api.iwFormatString(format, values);
            var state = h.StateOf(item);
            if (state == null)
                throw new InvalidOperationException("the item has no state");
            var type = state.GetType();
            runState = (type.GetProperty("RunState")?.GetValue(state)
                        ?? type.GetField("RunState", BindingFlags.Public | BindingFlags.Instance)?.GetValue(state))
                       ?.ToString() ?? "(no RunState)";
            var next = type.GetProperty("NextWakeup")?.GetValue(state)
                       ?? type.GetField("NextWakeup", BindingFlags.Public | BindingFlags.Instance)?.GetValue(state);
            wake = runState == "Sleeping" && next is ulong wakeup ? wakeup - last : 0;
        }
        finally
        {
            InWorldz.Phlox.Util.Clock.SetSourceForTesting(null);
        }
        return result;
    }

    private static void RunIwThrottle(StringBuilder sb, bool yengine)
    {
        // A: the throttle on (the pin's default, PhloxEngine.cs 310) with the
        // clock advancing: the call writes the 100 ms and the result stands.
        using (var h = new SchedulerHarness(withYEngine: yengine))
        {
            RequireEngines(h, yengine);
            UUID item = h.RezScript(ThrottleScript);
            var tap = new EventTap(h, item);
            ulong now = FrozenBase;
            InWorldz.Phlox.Util.Clock.SetSourceForTesting(() => now);
            if (!tap.PumpUntil(() => h.RunStateOf(item) == "Waiting", Cap))
                throw new InvalidOperationException("the throttle script did not settle: " + h.Diagnose(item));
            string result = DirectCall(h, item, "{0}|{1}", new LSLList(new object[] { "a", "b" }),
                advancing: true, out string runState, out ulong wake);
            if (runState != "Sleeping" || wake != 100 || result != "a|b")
                throw new InvalidOperationException(
                    $"the advanced throttle recorded {runState} wake {wake} result {result}");
            Line(sb, "section iw-throttle-advanced");
            Line(sb, "config FormatStringThrottle=true ChatThrottle=true clock=advancing");
            Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(ThrottleScript))));
            Line(sb, "result " + Hex(Encoding.UTF8.GetBytes(result)));
            Line(sb, "run-state " + runState);
            Line(sb, "wake " + wake);
            Line(sb, "queue " + tap.Queue().Count);
        }

        // B: the throttle off ([InWorldz.Phlox] FormatStringThrottle = false):
        // no read of the clock's movement, no sleep.
        using (var h = new SchedulerHarness(
                   cfg => cfg.Configs["InWorldz.Phlox"].Set("FormatStringThrottle", "false"),
                   withYEngine: yengine))
        {
            RequireEngines(h, yengine);
            UUID item = h.RezScript(ThrottleScript);
            var tap = new EventTap(h, item);
            ulong now = FrozenBase;
            InWorldz.Phlox.Util.Clock.SetSourceForTesting(() => now);
            if (!tap.PumpUntil(() => h.RunStateOf(item) == "Waiting", Cap))
                throw new InvalidOperationException("the throttle-off script did not settle: " + h.Diagnose(item));
            string result = DirectCall(h, item, "{0}|{1}", new LSLList(new object[] { "a", "b" }),
                advancing: true, out string runState, out ulong wake);
            if (runState != "Waiting" || result != "a|b")
                throw new InvalidOperationException(
                    $"the throttle-off call recorded {runState} wake {wake} result {result}");
            Line(sb, "section iw-throttle-off");
            Line(sb, "config FormatStringThrottle=false clock=advancing");
            Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(ThrottleScript))));
            Line(sb, "result " + Hex(Encoding.UTF8.GetBytes(result)));
            Line(sb, "run-state " + runState);
            Line(sb, "wake none");
            Line(sb, "queue " + tap.Queue().Count);
        }

        // C: the throttle on with the clock frozen: time2 == time1 on every
        // iteration, so the walk answers without a sleep.
        using (var h = new SchedulerHarness(withYEngine: yengine))
        {
            RequireEngines(h, yengine);
            UUID item = h.RezScript(ThrottleScript);
            var tap = new EventTap(h, item);
            ulong now = FrozenBase;
            InWorldz.Phlox.Util.Clock.SetSourceForTesting(() => now);
            if (!tap.PumpUntil(() => h.RunStateOf(item) == "Waiting", Cap))
                throw new InvalidOperationException("the frozen script did not settle: " + h.Diagnose(item));
            string result = DirectCall(h, item, "{0}|{1}", new LSLList(new object[] { "a", "b" }),
                advancing: false, out string runState, out ulong wake);
            if (runState != "Waiting" || result != "a|b")
                throw new InvalidOperationException(
                    $"the frozen throttle call recorded {runState} wake {wake} result {result}");
            Line(sb, "section iw-throttle-frozen");
            Line(sb, "config FormatStringThrottle=true clock=frozen");
            Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(ThrottleScript))));
            Line(sb, "result " + Hex(Encoding.UTF8.GetBytes(result)));
            Line(sb, "run-state " + runState);
            Line(sb, "wake none");
            Line(sb, "queue " + tap.Queue().Count);
        }

        // D: the over-limit path with the throttle on and the clock advancing.
        // The first replacement stays under 32768 units and writes the 100 ms;
        // the second passes it, the shout goes on DEBUG_CHANNEL, and the
        // ChatSleep's 15 ms replaces the 100 ms: the recorded wake is 15 and
        // the call answers "".
        using (var h = new SchedulerHarness(withYEngine: yengine))
        {
            RequireEngines(h, yengine);
            UUID item = h.RezScript(ThrottleScript);
            var tap = new EventTap(h, item);
            ulong now = FrozenBase;
            InWorldz.Phlox.Util.Clock.SetSourceForTesting(() => now);
            if (!tap.PumpUntil(() => h.RunStateOf(item) == "Waiting", Cap))
                throw new InvalidOperationException("the over-limit script did not settle: " + h.Diagnose(item));
            string format = new string('p', 32000) + "{0}{1}";
            var values = new LSLList(new object[] { new string('v', 100), new string('w', 1023) });
            string result = DirectCall(h, item, format, values,
                advancing: true, out string runState, out ulong wake);
            // A short window so the shout is recorded; the state and the wake
            // were read before the clock went back.
            tap.PumpFor(TimeSpan.FromMilliseconds(500));
            if (runState != "Sleeping" || wake != 15 || result != "")
                throw new InvalidOperationException(
                    $"the over-limit throttle call recorded {runState} wake {wake} result '{result}'");
            if (h.SaidOn.Count != 1)
                throw new InvalidOperationException($"the over-limit call shouted {h.SaidOn.Count} lines, not one");
            var (shoutChannel, shoutMessage) = h.SaidOn[0];
            string expected =
                "Script error: LSL Runtime Error: Return value from iwFormatString is greater than 64kb";
            if (shoutChannel != global::Phlox.ScriptEngine.SlConst.DEBUG_CHANNEL || shoutMessage != expected)
                throw new InvalidOperationException("the over-limit shout is " + shoutChannel + " " + shoutMessage);
            Line(sb, "section iw-throttle-over");
            Line(sb, "config FormatStringThrottle=true ChatThrottle=true clock=advancing");
            Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(ThrottleScript))));
            Line(sb, "result " + Hex(Encoding.UTF8.GetBytes(result)));
            foreach (var (channel, message) in h.SaidOn)
                Line(sb, "said " + channel + " " + Hex(Encoding.UTF8.GetBytes(message)));
            Line(sb, "run-state " + runState);
            Line(sb, "wake " + wake);
            Line(sb, "queue " + tap.Queue().Count);
        }
    }
}