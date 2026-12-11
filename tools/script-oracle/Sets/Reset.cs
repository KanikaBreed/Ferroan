// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// reset.txt: P4.19g's four runs on a hand-driven engine clock (Clock
// .SetSourceForTesting): a state change posts state_exit then state_entry and
// clears the queue and the listens, a timer is re-armed only when the new
// state has timer(), a reset does not keep globals, and the sixth reset in one
// clock second sleeps 5 s. reset.lsl holds the four scripts, each after a
// "// == <name> ==" marker line. Every run's event list is the completed
// events in order; a timer handler is captured as it runs, inside the pass
// that woke it (EventTap's post hook).

namespace Ferroan.ScriptOracle;

internal static partial class Program
{
    private sealed class ResetSet : RecordingSet
    {
        public override string Name => "reset";

        public override string Record(string revision, bool yengine) => RunReset(revision, yengine);

        public override IEnumerable<(string Name, string Text)> Inputs =>
            new[] { ("reset.lsl", ResetLsl()) };
    }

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
}
