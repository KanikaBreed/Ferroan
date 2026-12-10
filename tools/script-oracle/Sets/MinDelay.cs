// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// mindelay.txt: P4.19f's minimum event delay on a hand-driven engine clock:
// llMinEventDelay(0.5) sets a 500 ms floor, the script's own start arms it (the
// load posts the changed bits its state source brings - the region start's -
// and that handler's start is the first after the floor was set), and a touch
// and a scale or position changed arriving inside the window stay queued on
// the script's own queue instead of running or dropping, until the floor's
// wake delivers them in order. mindelay.lsl holds the script. The floor, the
// armed wake, the held queue and the changed masks are read from the engine's
// own state, not written from the recorder's constants.

namespace Ferroan.ScriptOracle;

internal static partial class Program
{
    private sealed class MinDelaySet : RecordingSet
    {
        public override string Name => "mindelay";

        public override string Record(string revision, bool yengine) => RunMinDelay(revision, yengine);

        public override IEnumerable<(string Name, string Text)> Inputs =>
            new[] { ("mindelay.lsl", MinDelayScript) };
    }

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
}
