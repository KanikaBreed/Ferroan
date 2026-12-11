// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// Pumps the harness's two schedulers by hand for the recording sets that
// need to see every event one script is posted (P4.19).

namespace Ferroan.ScriptOracle;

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
    private readonly List<(SupportedEventList.Events Type, bool Ran, DetectVariables[] Detects)> m_done = new();
    private readonly List<PostedEvent> m_order = new();
    private readonly List<string> m_sawLog = new();
    private int m_hookCalls;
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
            Interlocked.Increment(ref m_hookCalls);
            original();
            Tap();
        };
        field.SetValue(m_exe, hooked);
    }

    /// <summary>How many times the scheduler called the hooked work-arrived callback: a post the
    /// hook never saw did not go through it, and a sensor failure quotes this number.</summary>
    public int HookCalls => Volatile.Read(ref m_hookCalls);

    /// <summary>Every event the tap first saw in the pending list, in order, with the thread that saw it.</summary>
    public IReadOnlyList<string> Saw
    {
        get { lock (m_sawLog) return m_sawLog.ToArray(); }
    }

    /// <summary>The pending list as it stands: each post's item, event type, whether its Completed is
    /// set, and whether the tap has seen it. A sweep's event missing from here and from the done log
    /// left the list without ever being scanned.</summary>
    public string PendingDump()
    {
        object queue = m_pending.GetValue(m_exe)!;
        lock (queue)
        {
            var sb = new StringBuilder();
            foreach (object pe in (IEnumerable)queue)
            {
                var itemId = (UUID)pe.GetType().GetField("ItemId")!.GetValue(pe)!;
                var evt = (PostedEvent)pe.GetType().GetField("Evt")!.GetValue(pe)!;
                sb.Append(" pe ").Append(itemId == m_item ? "item" : itemId.ToString())
                  .Append(' ').Append(evt.EventType)
                  .Append(evt.Completed == null ? " unwrapped" : " wrapped")
                  .Append(m_seen.Contains(evt) ? " seen" : " unseen");
            }
            return sb.Length == 0 ? " pe none" : sb.ToString();
        }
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

    /// <summary>
    /// The detect records the completed events of one type carried, in completion
    /// order. The snapshot is the posted event's own <c>DetectVars</c>, taken when
    /// the tap first saw the event in the pending list: the scheduler does not
    /// change them, and a sweep's records are what the sensor run records.
    /// </summary>
    public IReadOnlyList<DetectVariables[]> DetectsOf(SupportedEventList.Events type)
    {
        lock (m_done) return m_done.Where(d => d.Type == type).Select(d => d.Detects ?? Array.Empty<DetectVariables>()).ToArray();
    }

    public bool Finished(SupportedEventList.Events type)
    {
        lock (m_done) return m_done.Any(d => d.Type == type);
    }

    /// <summary>The events the tap saw, in the order they arrived.</summary>
    public IReadOnlyList<PostedEvent> Seen()
    {
        lock (m_order) return m_order.ToArray();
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

    /// <summary><see cref="PumpUntil"/> over a group of taps on one engine; false on the cap.</summary>
    public bool PumpGroupUntil(IReadOnlyList<EventTap> group, Func<bool> done, TimeSpan cap)
    {
        var until = DateTime.UtcNow + cap;
        while (!done())
        {
            if (DateTime.UtcNow >= until) return false;
            if (!GroupPassOnce(group)) Thread.Sleep(1);
        }
        return true;
    }

    /// <summary><see cref="PumpFor"/> over a group of taps on one engine.</summary>
    public void PumpGroupFor(IReadOnlyList<EventTap> group, TimeSpan how)
    {
        var until = DateTime.UtcNow + how;
        while (DateTime.UtcNow < until)
            if (!GroupPassOnce(group)) Thread.Sleep(1);
    }

    /// <summary>
    /// One pass of a group of taps on one engine: the loader's DoWork once, every tap in the
    /// group wraps the pending events of its own item, the engine's object posts are waited
    /// for (<see cref="Program.LanesDrained"/>) and every tap wraps again, then the execution
    /// scheduler's DoWork once and every tap checks its item's running event. A tap that
    /// pumped alone would let the other items' events run unwrapped: the scheduler would run
    /// an event the tap never saw, and the tap would miss it. The wait is what makes the
    /// second wrap enough: an object post reaches the scheduler's queue from the thread pool
    /// (PhloxEngine.PostObjectEvent and DrainPrimLane), and ObjectPostsInFlight counts the
    /// posts not yet delivered, so at zero every posted event is on the queue and no post can
    /// land between the wrap and the pass that runs it. Bounded: a post that never lands stops
    /// the run at the wait's cap.
    /// </summary>
    private bool GroupPassOnce(IReadOnlyList<EventTap> group)
    {
        object l = m_loaderWork.Invoke(m_loader, null);
        foreach (EventTap tap in group) tap.Tap();
        Program.LanesDrained(m_h.Engine);
        foreach (EventTap tap in group) tap.Tap();
        object e = m_exeWork.Invoke(m_exe, null);
        foreach (EventTap tap in group) tap.CheckRunning();
        return Pending(l) || Pending(e);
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
                lock (m_order) m_order.Add(evt);
                if (evt.EventType == SupportedEventList.Events.CHANGED && evt.Args is { Length: > 0 })
                {
                    int mask = Convert.ToInt32(evt.Args[0], CultureInfo.InvariantCulture);
                    lock (m_changedMasks) m_changedMasks.Add(mask);
                }
                lock (m_sawLog) m_sawLog.Add(evt.EventType + " @ " + ThreadName());
                DetectVariables[] detects = evt.DetectVars;
                Action earlier = evt.Completed;
                evt.Completed = () =>
                {
                    bool ran = ReferenceEquals(RunningEvent(), evt);
                    lock (m_done) m_done.Add((evt.EventType, ran, detects));
                    earlier?.Invoke();
                };
            }
        }
    }

    private static string ThreadName()
        => Thread.CurrentThread.Name ?? ("tid" + Thread.CurrentThread.ManagedThreadId);

    private void CheckRunning()
    {
        PostedEvent running = RunningEvent();
        if (running == null) return;
        // m_seen is written under the pending queue's lock (Tap), so read it under
        // the same lock: a post can arrive on another thread — a link message's
        // post runs on the prim's pool lane, and the work-arrived hook taps there —
        // so an unlocked Contains would be an unsynchronised read against a write.
        object queue = m_pending.GetValue(m_exe)!;
        bool seen;
        lock (queue) seen = m_seen.Contains(running);
        if (!seen)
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
