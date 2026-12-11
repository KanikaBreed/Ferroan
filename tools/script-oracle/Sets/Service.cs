// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// service.txt: P4.19n's service-call lane (Q270). On the frozen engine clock
// and the code-default deferral mode `auto` (PhloxEngine.cs 328: the shipped
// ini leaves the line commented, RegionServerDefaults.ini 2590), three runs
// and four sections: one parked call held at a gate the run controls and the
// single delivery when the worker and the deadline both finish (one harness),
// the FailureValue when the deadline wins and the late answer is dropped (a
// second), and the async lane's cap of 6 in flight, MAX_ASYNC_WORKERS (a
// third). The calls are held at a stub in front of the test scene's
// user-account service - the pin's own test seam (ServiceCallDeferralTests.
// ServiceGate and InstallAccountDelay, MPL-2.0, not copied) - so the values
// the scripts receive are the real ones and only the latency is injected.
// Each section asserts the behavior the row names before it records what the
// engine did, and the lane's defaults - the deferral mode, the thread cap and
// the call timeout - are read back from the engine's own state, not written
// from the recorder's constants. service.lsl holds the scripts behind the
// same marker lines.

using System.Runtime.ExceptionServices;
using InWorldz.Phlox.Glue;
using OpenSim.Services.Interfaces;

namespace Ferroan.ScriptOracle;

internal static partial class Program
{
    private sealed class ServiceSet : RecordingSet
    {
        public override string Name => "service";

        public override string Record(string revision, bool yengine) => RunServiceCall(revision, yengine);

        public override IEnumerable<(string Name, string Text)> Inputs =>
            new[] { ("service.lsl", ServiceLsl()) };
    }    // ── The service-call lane (P4.19n) ────────────────────────────────────────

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
}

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
