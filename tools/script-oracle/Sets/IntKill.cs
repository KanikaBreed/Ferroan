// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// int-kill.txt: P4.F1.2's kill case (Q336): a script that says "before", calls
// llModPow with modulus 0 and would say "after", run on the pin's engine with
// a fixed asset key. The recording holds the pin's TerminateWithError stop:
// the say it made before, the shout on DEBUG_CHANNEL carrying the asset key and
// the engine's message, the status the pin reads for the dead script, and that
// it is off the run queue. "after" is never said. int-kill.lsl is the script.

namespace Ferroan.ScriptOracle;

internal static partial class Program
{
    private sealed class IntKillSet : RecordingSet
    {
        public override string Name => "int-kill";

        public override string Record(string revision, bool yengine) => RunIntKill(revision, yengine);

        public override IEnumerable<(string Name, string Text)> Inputs =>
            new[] { ("int-kill.lsl", KillScript) };
    }

    // The script asset the kill run rez's with (Q336). The pin's
    // TerminateWithError shouts the script's asset key
    // (PhloxExecutionScheduler.cs 3475), so the kill run rez's with a fixed
    // asset id and the recording carries it; the item id stays the harness's.
    private static readonly UUID KillAsset = new("00000000-0000-0000-0000-000000005555");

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
}
