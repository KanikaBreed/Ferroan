// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// timers.txt: P4.19b's timer rules (Q258) on a hand-driven engine clock: a
// below-floor llSetTimerEvent request becomes the floor, zero and negative
// stop the timer and are not raised, a timer that fired while the script
// slept waits as the one queued timer, a re-arm replaces it, and the next
// arm is the delivery of the event, not its fire. timers.lsl holds the
// script; one channel-7 listen drives every stage. Each section opens one
// run; every number is read from the engine's own state, not written from
// the recorder's constants, and `wake` is the sleep heap's earliest
// ReadyOn as an offset from the section's frozen-clock reading.

namespace Ferroan.ScriptOracle;

internal static partial class Program
{
    private sealed class TimersSet : RecordingSet
    {
        public override string Name => "timers";

        public override string Record(string revision, bool yengine) => RunTimers(revision, yengine);

        public override IEnumerable<(string Name, string Text)> Inputs =>
            new[] { ("timers.lsl", TimerScript) };
    }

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
}
