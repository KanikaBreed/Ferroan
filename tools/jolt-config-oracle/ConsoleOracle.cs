// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// Calls the pinned jolt console formatters and the charframe handler.
// Registered names, capacity text and metrics text come from fixed counts.
// Process RSS and the process thread count are masked. Queries that need a
// body are not called. JoltScene.cs 626-647, 665-675, 751-759 and 2836-2874.
// CapacityReport.cs 1-141. JoltMetrics.cs 96-109 and 166-189.
using System.Globalization;
using System.Reflection;
using System.Security.Cryptography;
using System.Text;
using Microsoft.Extensions.Logging;
using OpenSim.Framework;
using OpenSim.Region.PhysicsModules.Jolt;
using OpenSim.Region.PhysicsModules.Jolt.Backend;

namespace Ferroan.JoltConfigOracle;

static class ConsoleOracle
{
    const string Region = "North";

    internal static string Capture()
    {
        string first = Build();
        string second = Build();
        if (first != second)
            throw new InvalidOperationException("console text differed between two reads");
        return first;
    }

    static string Build()
    {
        CultureInfo culture = CultureInfo.CurrentCulture;
        CultureInfo ui = CultureInfo.CurrentUICulture;
        CultureInfo.CurrentCulture = CultureInfo.InvariantCulture;
        CultureInfo.CurrentUICulture = CultureInfo.InvariantCulture;
        ICommandConsole previous = MainConsole.Instance;
        try
        {
            return BuildInvariant();
        }
        finally
        {
            CultureInfo.CurrentCulture = culture;
            CultureInfo.CurrentUICulture = ui;
            MainConsole.Instance = previous;
        }
    }

    static string BuildInvariant()
    {
        ResetMetrics();
        long tick = 1000;
        SetClock(() => tick);
        var logger = new LineLogger();
        SetLog(logger);

        var cases = new List<(string Name, string Body)>();
        cases.Add(("register", RegisterText()));

        Type report = ReportType();
        cases.Add(("capacity-quiet", Normalize(Render(report, Quiet(), 0, 0, null, null))));
        object advanced = Substeps(45f, 100.0);
        string limited = JoltPhysicsBackend.JobPoolLimitReason(4, Unrecorded());
        cases.Add(("capacity-busy", Normalize(Render(report, Busy(limited), 8, 2, advanced, "fixed-interval"))));
        object fresh = Substeps(11.5f, null);
        cases.Add(("capacity-deterministic", Normalize(Render(report, Deterministic(), 1, 0, fresh, null))));

        cases.Add(("warning-none", TextOrNull(Warning(report, Quiet(), Quiet(), 10.0))));
        cases.Add(("warning-contact", TextOrNull(Warning(report, Quiet(), ContactFull(), 10.0))));
        cases.Add(("warning-manifold-refused", TextOrNull(Warning(report, Quiet(), ManifoldRefused(), 10.0))));
        cases.Add(("warning-refused", TextOrNull(Warning(report, Quiet(), RefusedOnly(), 10.0))));
        cases.Add(("warning-all-flags", TextOrNull(Warning(report, Quiet(), AllFlags(), 10.0))));

        cases.Add(("gate-under", TextOrNull(Gate(report, 39.0, 200.0, 0, 1))));
        cases.Add(("gate-edge", TextOrNull(Gate(report, 40.0, 200.0, 0, 1))));
        cases.Add(("gate-over", TextOrNull(Gate(report, 50.0, 200.0, 1, 2))));
        cases.Add(("gate-no-frame", TextOrNull(Gate(report, 50.0, 0.0, 0, 1))));

        cases.Add(("threads-automatic", (string)Invoke(report, "JobThreadsHow", Quiet())));
        cases.Add(("threads-set", (string)Invoke(report, "JobThreadsHow", Busy(limited))));
        cases.Add(("threads-deterministic", (string)Invoke(report, "JobThreadsHow", Deterministic())));
        cases.Add(("pools-startup-one", (string)Invoke(report, "JobPoolsStartup", Quiet())));
        PhysicsCapacityStats manyPools = Quiet();
        manyPools.JobPools = 3;
        manyPools.JobThreadsPerPool = 1;
        cases.Add(("pools-startup-many", (string)Invoke(report, "JobPoolsStartup", manyPools)));
        cases.Add(("pools-in-use", (string)Invoke(report, "PoolsInUse", Quiet())));
        cases.Add(("pools-limited", (string)Invoke(report, "PoolsInUse", Busy(limited))));
        cases.Add(("pool-limit-one", TextOrNull(PoolLimit(report, 1))));
        cases.Add(("pool-limit-four", TextOrNull(PoolLimit(report, 4))));
        cases.Add(("pool-limit-clamp", TextOrNull(PoolLimit(report, 100))));
        cases.Add(("pool-limit-unset", TextOrNull(PoolLimit(report, 0))));

        var console = new CapturingConsole();
        MainConsole.Instance = console;
        JoltScene scene = NewScene();
        IPhysicsBackend backend = IdleBackend();
        SetBackend(scene, backend);

        console.Clear();
        Handle(scene, new[] { "jolt", "metrics" });
        cases.Add(("metrics-before", JoinLines(console.Lines)));

        logger.Lines.Clear();
        MetricsType().GetMethod("RecordRegionInit").Invoke(null, new object[] { Region, 2L * 1024L * 1024L });
        if (logger.Lines.Count != 1)
            throw new InvalidOperationException("region init logged " + logger.Lines.Count + " lines");
        cases.Add(("metrics-init", Mask(logger.Lines[0])));

        tick = 31001;
        RecordOneStep();
        console.Clear();
        Handle(scene, new[] { "jolt", "metrics" });
        cases.Add(("metrics-after", JoinLines(console.Lines)));
        cases.Add(("metrics-two", TwoRegionReport()));

        cases.Add(("charframe-default", CharFrame(scene, backend, console, 10, new[] { "jolt", "charframe" })));
        cases.Add(("charframe-one", CharFrame(scene, backend, console, 0, new[] { "jolt", "charframe", "1" })));
        cases.Add(("charframe-bad", CharFrame(scene, backend, console, 4, new[] { "jolt", "charframe", "nope" })));
        cases.Add(("charframe-zero", CharFrame(scene, backend, console, 7, new[] { "jolt", "charframe", "0" })));
        cases.Add(("charframe-negative", CharFrame(scene, backend, console, 100, new[] { "jolt", "charframe", "-5" })));
        cases.Add(("charframe-spaced", CharFrame(scene, backend, console, 10, new[] { "jolt", "charframe", " 2 " })));
        cases.Add(("charframe-nul", CharFrame(scene, backend, console, 10, new[] { "jolt", "charframe", "2\0" })));
        cases.Add(("charframe-nul-before-end", CharFrame(scene, backend, console, 10, new[] { "jolt", "charframe", "2 \0" })));
        cases.Add(("charframe-nul-then-space", CharFrame(scene, backend, console, 10, new[] { "jolt", "charframe", "2\0 " })));

        console.Clear();
        Handle(scene, new[] { "jolt", "nope" });
        cases.Add(("usage-unknown", JoinLines(console.Lines)));

        SetBackend(scene, null);
        console.Clear();
        Handle(scene, new[] { "jolt", "capacity" });
        cases.Add(("no-backend", JoinLines(console.Lines)));

        SetBackend(scene, backend);
        console.Scene = OtherScene();
        console.Clear();
        Handle(scene, new[] { "jolt", "charframe" });
        if (console.Lines.Count != 0)
            throw new InvalidOperationException("a different console scene produced text");
        cases.Add(("wrong-scene", ""));
        console.Scene = null;

        return Format(cases);
    }

    static string RegisterText()
    {
        var commands = new CapturedCommands();
        CommandDelegate readOnly = (_, _) => { };
        MethodInfo method = typeof(JoltScene).GetMethod(
            "RegisterConsoleCommands", BindingFlags.Static | BindingFlags.NonPublic);
        method.Invoke(null, new object[] { commands, readOnly });
        if (commands.Adds != 1)
            throw new InvalidOperationException("jolt registration count " + commands.Adds);

        string usage = (string)typeof(JoltScene).GetField(
            "ReadOnlyUsage", BindingFlags.Static | BindingFlags.NonPublic).GetValue(null);
        string[] names = (string[])typeof(JoltScene).GetField(
            "ReadOnlyCommands", BindingFlags.Static | BindingFlags.NonPublic).GetValue(null);
        if (names.Length != 12)
            throw new InvalidOperationException("command name count " + names.Length);
        if (commands.Help != usage || commands.Command != "jolt" || commands.Shared || commands.Module != "Physics")
            throw new InvalidOperationException("jolt registration does not match the read-only constants");

        var text = new StringBuilder();
        text.Append("module ").Append(commands.Module).Append('\n');
        text.Append("shared false\n");
        text.Append("command ").Append(commands.Command).Append('\n');
        text.Append("adds 1\n");
        text.Append("usage ").Append(usage).Append('\n');
        text.Append("description ").Append(commands.LongHelp).Append('\n');
        foreach (string name in names)
            text.Append("name ").Append(name).Append('\n');
        return text.ToString().TrimEnd('\n');
    }

    static string CharFrame(JoltScene scene, IPhysicsBackend backend, CapturingConsole console, long step, string[] cmd)
    {
        SetStaticTrace(false);
        SetStep(scene, step);
        console.Clear();
        Handle(scene, cmd);
        long until = (long)Field(scene, "_charFrameUntil");
        bool after = StaticTrace();
        string spoken = JoinLines(console.Lines);
        SetStep(scene, until);
        Trace(scene, backend);
        bool atUntil = StaticTrace();
        SetStep(scene, until + 1);
        Trace(scene, backend);
        bool past = StaticTrace();
        var text = new StringBuilder();
        text.Append("until ").Append(until.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("trace_command ").Append(after ? "true" : "false").Append('\n');
        text.Append("trace_at_until ").Append(atUntil ? "true" : "false").Append('\n');
        text.Append("trace_past ").Append(past ? "true" : "false").Append('\n');
        text.Append(spoken);
        return text.ToString();
    }

    static string Format(List<(string Name, string Body)> cases)
    {
        var body = new StringBuilder();
        body.Append("format 1\n");
        body.Append("simulated false\n");
        body.Append("native unloaded\n");
        body.Append("clock injected\n");
        body.Append("masked rss process-threads\n");
        body.Append("body_queries not_called\n");
        foreach (var item in cases)
        {
            byte[] raw = Encoding.UTF8.GetBytes(item.Body);
            body.Append("case ").Append(item.Name).Append(' ')
                .Append(raw.Length.ToString(CultureInfo.InvariantCulture)).Append('\n');
            body.Append(item.Body);
            body.Append('\n');
        }
        string payload = body.ToString();
        string digest = Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(payload)));
        return payload + "digest " + digest + "\n";
    }

    static PhysicsCapacityStats Quiet()
    {
        return new PhysicsCapacityStats
        {
            LiveBodyCount = 4,
            ActiveBodyCount = 2,
            MaxBodies = 1024,
            MaxBodyPairs = 8,
            MaxContactConstraints = 16,
            LastUpdateError = PhysicsUpdateErrors.None,
            CharacterCount = 1,
            ContactRingCapacity = 64,
            JobPools = 1,
            JobThreadsPerPool = 2,
            JobThreadCount = 2,
            JobThreadSource = JobThreadSource.Automatic,
            PoolIndex = 0,
            PoolPeakInside = 1,
            JobPoolsRequested = 1,
        };
    }

    static PhysicsCapacityStats Busy(string limitedBy)
    {
        return new PhysicsCapacityStats
        {
            RejectedNonFinite = 3,
            RayCasts = 6,
            RayCastsRefused = 1,
            RayCastsCutShort = 1,
            RayCastMsTotal = 2.0,
            RayCastMsMaxHeartbeat = 1.25,
            ScriptRayCasts = new RayCastBudgetStats { Casts = 4, Refused = 1, CutShort = 0, MsTotal = 1.5 },
            SimulatorRayCasts = new RayCastBudgetStats { Casts = 2, Refused = 0, CutShort = 1, MsTotal = 0.5 },
            ManifoldCacheFullSteps = 2,
            BodyPairCacheFullSteps = 0,
            ContactConstraintsFullSteps = 5,
            LastUpdateError = PhysicsUpdateErrors.ManifoldCacheFull | PhysicsUpdateErrors.ContactConstraintsFull,
            BodyCreateFailures = 3,
            LiveBodyCount = 10,
            ActiveBodyCount = 7,
            MaxBodies = 1024,
            MaxBodyPairs = 4096,
            MaxContactConstraints = 2048,
            CharacterCount = 2,
            ContactRingCapacity = 128,
            DroppedContacts = 9,
            JobThreadCount = 8,
            JobPools = 1,
            JobThreadsPerPool = 4,
            JobThreadSource = JobThreadSource.Set,
            PoolIndex = 0,
            UpdateGateWaits = 6,
            UpdateGateWaitMsTotal = 12.5,
            UpdateGateWaitMsMax = 4.5,
            PoolPeakInside = 1,
            JobPoolFairHandoff = true,
            JobPoolsRequested = 4,
            JobPoolsLimitedBy = limitedBy,
            RegionLockWaits = 2,
            RegionLockWaitMsTotal = 1.5,
            RegionLockWaitMsMax = 1.0,
        };
    }

    static PhysicsCapacityStats Deterministic()
    {
        PhysicsCapacityStats stats = Quiet();
        stats.JobThreadSource = JobThreadSource.Deterministic;
        stats.JobThreadCount = 1;
        stats.JobThreadsPerPool = 1;
        stats.JobPools = 1;
        return stats;
    }

    static PhysicsCapacityStats ContactFull()
    {
        PhysicsCapacityStats stats = Quiet();
        stats.ContactConstraintsFullSteps = 37;
        return stats;
    }

    static PhysicsCapacityStats ManifoldRefused()
    {
        PhysicsCapacityStats stats = Quiet();
        stats.ManifoldCacheFullSteps = 2;
        stats.BodyCreateFailures = 3;
        return stats;
    }

    static PhysicsCapacityStats RefusedOnly()
    {
        PhysicsCapacityStats stats = Quiet();
        stats.BodyCreateFailures = 3;
        return stats;
    }

    static PhysicsCapacityStats AllFlags()
    {
        PhysicsCapacityStats stats = Quiet();
        stats.ContactConstraintsFullSteps = 4;
        stats.BodyPairCacheFullSteps = 5;
        stats.ManifoldCacheFullSteps = 6;
        return stats;
    }

    static JoltNativeInfo Unrecorded()
    {
        return new JoltNativeInfo("linux-x64", "unloaded", "00", null);
    }

    static object PoolLimit(Type report, int requested)
    {
        return Invoke(report, "JobPoolLimitWarning", requested, Unrecorded());
    }

    static object Warning(Type report, PhysicsCapacityStats prev, PhysicsCapacityStats cur, double seconds)
    {
        return Invoke(report, "Warning", Region, prev, cur, seconds);
    }

    static object Gate(Type report, double waitMs, double frameMs, int pool, int pools)
    {
        return Invoke(report, "GateWarning", Region, waitMs, frameMs, pool, pools);
    }

    static string Render(Type report, PhysicsCapacityStats stats, int overflow, int full, object substeps, string interval)
    {
        object text = Invoke(report, "Render", Region, stats, 32, (long)overflow, 8, (long)full, 16, 1L, substeps, interval);
        return (string)text;
    }

    static object Substeps(float rate, double? frame)
    {
        Type type = typeof(JoltScene).Assembly.GetType("OpenSim.Region.PhysicsModules.Jolt.SubstepAccumulator");
        object accumulator = Activator.CreateInstance(
            type, BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic, null, new object[] { rate }, null);
        if (frame is double seconds)
        {
            MethodInfo advance = type.GetMethod("Advance", BindingFlags.Instance | BindingFlags.NonPublic);
            advance.Invoke(accumulator, new object[] { seconds });
        }
        return accumulator;
    }

    static string TwoRegionReport()
    {
        ResetMetrics();
        long tick = 1000;
        SetClock(() => tick);
        MetricsType().GetMethod("RecordRegionInit").Invoke(null, new object[] { "North", 2L * 1024L * 1024L });
        MetricsType().GetMethod("RecordRegionInit").Invoke(null, new object[] { "South", 4L * 1024L * 1024L });
        RecordNamedStep("North", 2.5f, 4);
        RecordNamedStep("South", 1.0f, 1);
        string report = Mask((string)MetricsType().GetMethod("Report").Invoke(null, null));
        int sum = report.IndexOf(" | whole-process step-sum", StringComparison.Ordinal);
        int north = report.IndexOf(" | North:", StringComparison.Ordinal);
        int south = report.IndexOf(" | South:", StringComparison.Ordinal);
        if (sum < 0 || north < 0 || south < 0 || north > sum || south > sum)
            throw new InvalidOperationException("two-region report did not list both regions before the process sum");
        return StableRegionReport(report);
    }

    static string StableRegionReport(string masked)
    {
        const string marker = " | whole-process step-sum";
        int sum = masked.IndexOf(marker, StringComparison.Ordinal);
        int first = masked.IndexOf(" | ", StringComparison.Ordinal);
        if (sum < 0 || first < 0 || first >= sum)
            throw new InvalidOperationException("metrics report has no region row before the process sum");
        string head = masked.Substring(0, first);
        string middle = masked.Substring(first + 3, sum - (first + 3));
        string tail = masked.Substring(sum);
        string[] parts = middle.Split(" | ", StringSplitOptions.None);
        if (parts.Length != 2)
            throw new InvalidOperationException("metrics report region rows " + parts.Length);
        Array.Sort(parts, StringComparer.Ordinal);
        return head + " | " + string.Join(" | ", parts) + tail;
    }

    static void RecordNamedStep(string region, float ms, int active)
    {
        Type timingType = typeof(JoltScene).Assembly.GetType("OpenSim.Region.PhysicsModules.Jolt.HeartbeatTiming");
        object timing = Activator.CreateInstance(timingType);
        MethodInfo record = MetricsType().GetMethod("RecordStep");
        record.Invoke(null, new object[] { region, ms, active, timing, 0.0, 90.0, 0L, 0L });
    }

    static void RecordOneStep()
    {
        Type timingType = typeof(JoltScene).Assembly.GetType("OpenSim.Region.PhysicsModules.Jolt.HeartbeatTiming");
        object timing = Activator.CreateInstance(timingType);
        SetMember(timingType, timing, "StepMaxMs", 1.5);
        SetMember(timingType, timing, "PoolWaits", 2);
        SetMember(timingType, timing, "PoolWaitMs", 4.0);
        SetMember(timingType, timing, "PoolWaitMaxMs", 3.25);
        SetMember(timingType, timing, "PoolHeldByAtMax", "South");
        SetMember(timingType, timing, "LockWaits", 1);
        SetMember(timingType, timing, "LockWaitMs", 0.5);
        SetMember(timingType, timing, "LockWaitMaxMs", 0.5);
        MethodInfo record = MetricsType().GetMethod("RecordStep");
        record.Invoke(null, new object[] { Region, 2.5f, 4, timing, 12.0, 90.0, 7L, 8L });
    }

    static void SetMember(Type type, object target, string name, object value)
    {
        FieldInfo field = type.GetField(name, BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic);
        field.SetValue(target, value);
    }

    static Type ReportType()
    {
        return typeof(JoltScene).Assembly.GetType("OpenSim.Region.PhysicsModules.Jolt.CapacityReport");
    }

    static object Invoke(Type type, string name, params object[] args)
    {
        MethodInfo method = type.GetMethod(name, BindingFlags.Static | BindingFlags.Public | BindingFlags.NonPublic);
        if (method == null)
            throw new InvalidOperationException("missing " + name);
        return method.Invoke(null, args);
    }

    static JoltScene NewScene()
    {
        var scene = new JoltScene();
        typeof(JoltScene).GetProperty("RegionName").GetSetMethod(true).Invoke(scene, new object[] { Region });
        return scene;
    }

    static void Handle(JoltScene scene, string[] cmd)
    {
        MethodInfo method = typeof(JoltScene).GetMethod(
            "HandleJoltConsole", BindingFlags.Instance | BindingFlags.NonPublic);
        method.Invoke(scene, new object[] { "Physics", cmd });
    }

    static void Trace(JoltScene scene, IPhysicsBackend backend)
    {
        MethodInfo method = typeof(JoltScene).GetMethod(
            "TraceCharFrame", BindingFlags.Instance | BindingFlags.NonPublic);
        method.Invoke(scene, new object[] { backend });
    }

    static void SetBackend(JoltScene scene, IPhysicsBackend backend)
    {
        typeof(JoltScene).GetField("_backend", BindingFlags.Instance | BindingFlags.NonPublic)
            .SetValue(scene, backend);
    }

    static void SetStep(JoltScene scene, long step)
    {
        typeof(JoltScene).GetField("_stepCount", BindingFlags.Instance | BindingFlags.NonPublic)
            .SetValue(scene, step);
    }

    static object Field(JoltScene scene, string name)
    {
        return typeof(JoltScene).GetField(name, BindingFlags.Instance | BindingFlags.NonPublic).GetValue(scene);
    }

    static bool StaticTrace()
    {
        return (bool)typeof(JoltScene).GetField("CharJumpTrace", BindingFlags.Static | BindingFlags.NonPublic)
            .GetValue(null);
    }

    static void SetStaticTrace(bool value)
    {
        typeof(JoltScene).GetField("CharJumpTrace", BindingFlags.Static | BindingFlags.NonPublic)
            .SetValue(null, value);
    }

    static IPhysicsBackend IdleBackend()
    {
        return DispatchProxy.Create<IPhysicsBackend, ConsoleIdleBackend>();
    }

    static IScene OtherScene()
    {
        return DispatchProxy.Create<IScene, ConsoleIdleScene>();
    }

    static void ResetMetrics()
    {
        MetricsType().GetMethod("Reset", BindingFlags.Static | BindingFlags.NonPublic).Invoke(null, null);
    }

    static Type MetricsType()
    {
        return typeof(JoltScene).Assembly.GetType("OpenSim.Region.PhysicsModules.Jolt.JoltMetrics");
    }

    static void SetClock(Func<long> clock)
    {
        MetricsType().GetField("Clock", BindingFlags.Static | BindingFlags.NonPublic).SetValue(null, clock);
    }

    static void SetLog(ILogger logger)
    {
        MetricsType().GetProperty("Log", BindingFlags.Static | BindingFlags.NonPublic).SetValue(null, logger);
    }

    static string TextOrNull(object value)
    {
        return value as string ?? "null";
    }

    static string JoinLines(IReadOnlyList<string> lines)
    {
        return string.Join("\n", lines);
    }

    static string Normalize(string text)
    {
        return text.Replace("\r\n", "\n", StringComparison.Ordinal).Replace("\r", "\n", StringComparison.Ordinal);
    }

    static string Mask(string text)
    {
        text = Normalize(text);
        text = System.Text.RegularExpressions.Regex.Replace(text, @"RSS=\d+", "RSS=#");
        text = System.Text.RegularExpressions.Regex.Replace(text, @"threads=\d+", "threads=#");
        text = System.Text.RegularExpressions.Regex.Replace(text, @"process threads now = \d+", "process threads now = #");
        return text;
    }
}

public class ConsoleIdleBackend : DispatchProxy
{
    public ConsoleIdleBackend()
    {
    }

    protected override object Invoke(MethodInfo targetMethod, object[] args)
    {
        throw new InvalidOperationException("backend " + targetMethod.Name);
    }
}

public class ConsoleIdleScene : DispatchProxy
{
    public ConsoleIdleScene()
    {
    }

    protected override object Invoke(MethodInfo targetMethod, object[] args)
    {
        throw new InvalidOperationException("scene " + targetMethod.Name);
    }
}

sealed class CapturingConsole : ICommandConsole
{
    public List<string> Lines = new List<string>();
    public IScene Scene;

    public void Clear()
    {
        Lines.Clear();
    }

    public IScene ConsoleScene
    {
        get { return Scene; }
        set { Scene = value; }
    }

    public void Output(string format)
    {
        Lines.Add(ConsoleOracleMask.Apply(format));
    }

    public void Output(string format, params object[] components)
    {
        Lines.Add(ConsoleOracleMask.Apply(string.Format(CultureInfo.InvariantCulture, format, components)));
    }

    public string Prompt(string p) { throw new NotSupportedException(); }
    public string Prompt(string p, string def) { throw new NotSupportedException(); }
    public string Prompt(string p, List<char> excludedCharacters) { throw new NotSupportedException(); }
    public string Prompt(string p, string def, List<char> excludedCharacters, bool echo = true) { throw new NotSupportedException(); }
    public string Prompt(string prompt, string defaultresponse, List<string> options) { throw new NotSupportedException(); }

    public event OnOutputDelegate OnOutput { add { } remove { } }
    public ICommands Commands { get { throw new NotSupportedException(); } }
    public string DefaultPrompt { get { throw new NotSupportedException(); } set { throw new NotSupportedException(); } }
    public void Prompt() { throw new NotSupportedException(); }
    public void RunCommand(string cmd) { throw new NotSupportedException(); }
    public string ReadLine(string p, bool isCommand, bool e) { throw new NotSupportedException(); }
    public void WriteLine(string s) { throw new NotSupportedException(); }
    public void ReadConfig(Nini.Config.IConfigSource configSource) { throw new NotSupportedException(); }
    public void SetCntrCHandler(OnCntrCCelegate handler) { throw new NotSupportedException(); }
}

static class ConsoleOracleMask
{
    internal static string Apply(string text)
    {
        if (text == null)
            return "";
        text = text.Replace("\r\n", "\n", StringComparison.Ordinal).Replace("\r", "\n", StringComparison.Ordinal);
        text = System.Text.RegularExpressions.Regex.Replace(text, @"RSS=\d+", "RSS=#");
        text = System.Text.RegularExpressions.Regex.Replace(text, @"threads=\d+", "threads=#");
        text = System.Text.RegularExpressions.Regex.Replace(text, @"process threads now = \d+", "process threads now = #");
        return text;
    }
}

sealed class CapturedCommands : ICommands
{
    internal int Adds;
    internal string Module;
    internal bool Shared;
    internal string Command;
    internal string Help;
    internal string LongHelp;

    public void AddCommand(string module, bool shared, string command, string help, string longhelp, CommandDelegate fn)
    {
        Adds++;
        Module = module;
        Shared = shared;
        Command = command;
        Help = help;
        LongHelp = longhelp;
    }

    public void AddCommand(string module, bool shared, string command, string help, string longhelp, string descriptivehelp, CommandDelegate fn)
    {
        throw new NotSupportedException();
    }

    public void FromXml(System.Xml.XmlElement root, CommandDelegate fn) { throw new NotSupportedException(); }
    public List<string> GetHelp(string[] cmd) { throw new NotSupportedException(); }
    public bool HasCommand(string command) { throw new NotSupportedException(); }
    public string[] FindNextOption(string[] command, bool term) { throw new NotSupportedException(); }
    public string[] Resolve(string[] command) { throw new NotSupportedException(); }
    public System.Xml.XmlElement GetXml(System.Xml.XmlDocument doc) { throw new NotSupportedException(); }
}

sealed class LineLogger : ILogger
{
    internal readonly List<string> Lines = new List<string>();

    public IDisposable BeginScope<TState>(TState state)
    {
        return null;
    }

    public bool IsEnabled(LogLevel logLevel)
    {
        return logLevel != LogLevel.Debug;
    }

    public void Log<TState>(LogLevel logLevel, EventId eventId, TState state, Exception exception, Func<TState, Exception, string> formatter)
    {
        Lines.Add(formatter(state, exception));
    }
}
