// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// plugins.txt: P4.19k's restore recording (Q267) - the original listen handles, the
// timer interval and time left, the restored sensor and the minimum event delay, read
// back out of the engine after a <State Engine="XEngine"> document has been restored.
// The reader is the pin's processXstate (XMRInstCtor.cs 800-1147), reached the same way
// Q265's variables set reaches it: YEngine.SetXMLState (XMREngine.cs 1176-1229) writes the
// document's inner <ScriptState> as the item's .state file, the region's saved-state engine
// choice places the script on YEngine, and instantiation reads the file back. What this set
// adds over that one is the two children processXstate reads and Q265 left to later rows:
// the <Plugins> element, whose flat listener/timer/sensor items AsyncCommandManager.
// CreateFromData (AsyncCommandManager.cs 425-461) hands to the three shared plugins, and the
// <MinEventDelay> element (XMRInstCtor.cs 1081). The recording carries what the plugins and
// the instance hold afterwards - every listen's original handle, channel, name, key, message,
// active flag and regex bitfield; the timer's interval and the time left it was given; the
// sensor's six recorded fields; and the instance's minimum event delay - so a restore that
// renumbered a handle, dropped a plugin, reset a time left or left the delay at zero would
// not match. plugins.lsl is the script and plugins.xml the document.
//
// The timer's time left is the one number here that rides on the wall clock: ScriptTimer
// stores `next = DateTime.UtcNow.Ticks + timeLeft` (ScriptTimer.cs 173-196) and has no clock
// seam to freeze, unlike the Phlox runs. The run therefore reads it immediately after the
// synchronous restore, requires the elapsed since the document's value to be under half a
// second, and records it rounded to the nearest whole second - a figure that is the
// document's own whenever the requirement holds, so the fixture is byte-stable and a loaded
// host that pushed the elapsed past the half second fails the run instead of writing a
// fixture that would not reproduce.

namespace Ferroan.ScriptOracle;

using AsyncCommandManager = OpenSim.Region.ScriptEngine.Shared.Api.AsyncCommandManager;
using SensorRepeatPlugin = OpenSim.Region.ScriptEngine.Shared.Api.Plugins.SensorRepeat;
using ScriptTimerPlugin = OpenSim.Region.ScriptEngine.Shared.Api.Plugins.ScriptTimer;
using XMRInst = OpenSim.Region.ScriptEngine.Yengine.XMRInstance;

internal static partial class Program
{
    private sealed class PluginsSet : RecordingSet
    {
        public override string Name => "plugins";

        // The yengine flag does not reach this set: it stands YEngine up on its own harness
        // whatever the command line asked for, because the run is of YEngine's reader, so its
        // files are the same under --yengine as without (as the variables set does).
        public override string Record(string revision, bool yengine) => RunPlugins(revision);

        public override IEnumerable<(string Name, string Text)> Inputs =>
            new[]
            {
                ("plugins.lsl", PluginsScript),
                ("plugins.xml", PluginsDocument()),
            };
    }

    // ── The restore of listens, the timer, sensors and the delay (P4.19k) ─────────

    // The item and asset ids, pinned so the document and the recording reproduce. No other
    // set of this tool may pin either: the harness's asset service is shared by every run of
    // one process, so two runs that pin one asset id leave the later run's load reading the
    // earlier run's text (the collision Sets/Strings.cs records). The listener key and the
    // sensor key below are filter data the document carries and nothing in the harness reads,
    // so they may repeat ids elsewhere.
    private static readonly UUID PluginsItem = new("00000000-0000-0000-0000-000000002607");
    private static readonly UUID PluginsAsset = new("00000000-0000-0000-0000-000000002608");
    // PhloxEngineName is the variables set's, shared through the partial Program class.

    // The two listeners' filters. The handles (3 and 42) are the originals the document
    // carries and the recording must give back; a restore that renumbered handles from zero
    // would answer 0 and 1. The second listener is inactive, so a restore that hardcoded the
    // active flag would not match either.
    private const int ListenOneHandle = 3;
    private const int ListenOneChannel = 5;
    private const string ListenOneName = "alpha";
    private const string ListenOneMessage = "one";
    private static readonly UUID ListenOneKey = UUID.Zero;
    private const int ListenTwoHandle = 42;
    private const int ListenTwoChannel = 6;
    private const string ListenTwoName = "bob";
    private const string ListenTwoMessage = "two";
    private static readonly UUID ListenTwoKey = new("00000000-0000-0000-0000-000000000001");

    // The timer: an interval of 1800 s and a time left of 3600 s, both in the ticks
    // ScriptTimer stores (10,000,000 to the second), and both far out so the pin's
    // process-wide command-handler thread cannot fire the timer while the recorder reads it.
    // The time left differs from the interval on purpose, so a restore that reset the time
    // left to a whole interval would not match.
    private const long TimerIntervalTicks = 1800L * TimeSpan.TicksPerSecond;
    private const long TimerTimeLeftTicks = 3600L * TimeSpan.TicksPerSecond;

    // The sensor: a 3600 s repeat (again far out, so no sweep comes while the recorder
    // reads), filtering on the name and key below, type AGENT, range 20 m and arc a little
    // over half a turn. Its six fields are what AsyncCommandManager's "sensor" tag carries
    // (AsyncCommandManager.cs 413-419) and what the recording gives back.
    private const double SensorIntervalSeconds = 3600.0;
    private const string SensorName = "gamma";
    private static readonly UUID SensorKey = new("00000000-0000-0000-0000-000000000002");
    private const int SensorType = 1;
    private const float SensorRange = 20f;
    private const float SensorArc = 3.1415927f;

    // The minimum event delay, above the 0.001 s the instance's setter keeps (XMRInstMisc.cs
    // 307-320), so the engine holds it and a restore that left it at the default zero would
    // not match.
    private const double MinEventDelaySeconds = 0.75;

    /// <summary>
    /// P4.19k's script: a minimal default state. The run reads the engine's own plugin and
    /// instance state, not what the script says, so the script only has to compile and give
    /// the document a state to restore into; nothing it does can perturb the restored state,
    /// because the timer and the sensor are an hour out and no chat is driven onto the
    /// listeners' channels.
    /// </summary>
    private const string PluginsScript =
        "default\n"
        + "{\n"
        + "    state_entry()\n"
        + "    {\n"
        + "        llSay(0, \"plugins entry\");\n"
        + "    }\n"
        + "}\n";

    /// <summary>
    /// The document the reader takes. The outer element says <c>Engine="XEngine"</c> and the
    /// inner <c>ScriptState</c> carries no <c>Engine</c> attribute and a <c>Variables</c>
    /// child, the pair that sends <c>LoadScriptState</c> to <c>processXstate</c>
    /// (XMRInstCtor.cs 617-626); the <c>Variables</c> child need only be present, and is
    /// empty here. The <c>Plugins</c> element carries the flat items <c>processXstate</c>
    /// reads one <c>ReadXTypedValue</c> at a time (1051-1056): the three tags
    /// <c>AsyncCommandManager.GetSerializationData</c> writes (391-423) - "listener" with its
    /// count and 7-item records, "timer" with its count and interval/time-left pairs, "sensor"
    /// with its count and 6-field records - in the order that method writes them. The
    /// <c>MinEventDelay</c> element is read at 1081.
    /// </summary>
    private static string PluginsDocument() =>
        "<State Engine=\"XEngine\" UUID=\"00000000-0000-0000-0000-000000002607\" Asset=\"00000000-0000-0000-0000-000000002608\">\n"
        + "<ScriptState>\n"
        + "<State>default</State>\n"
        + "<Running>true</Running>\n"
        + "<Variables></Variables>\n"
        + "<Plugins>\n"
        + PluginTag("listener") + "\n"
        + PluginTag("System.Int32", "14") + "\n"
        + PluginTag("System.Boolean", "true") + "\n"
        + PluginTag("System.Int32", ListenOneHandle.ToString(CultureInfo.InvariantCulture)) + "\n"
        + PluginTag("System.Int32", ListenOneChannel.ToString(CultureInfo.InvariantCulture)) + "\n"
        + PluginTag("System.String", ListenOneName) + "\n"
        + PluginTag("OpenMetaverse.UUID", ListenOneKey.ToString()) + "\n"
        + PluginTag("System.String", ListenOneMessage) + "\n"
        + PluginTag("System.Int32", "0") + "\n"
        + PluginTag("System.Boolean", "false") + "\n"
        + PluginTag("System.Int32", ListenTwoHandle.ToString(CultureInfo.InvariantCulture)) + "\n"
        + PluginTag("System.Int32", ListenTwoChannel.ToString(CultureInfo.InvariantCulture)) + "\n"
        + PluginTag("System.String", ListenTwoName) + "\n"
        + PluginTag("OpenMetaverse.UUID", ListenTwoKey.ToString()) + "\n"
        + PluginTag("System.String", ListenTwoMessage) + "\n"
        + PluginTag("System.Int32", "0") + "\n"
        + PluginTag("timer") + "\n"
        + PluginTag("System.Int32", "2") + "\n"
        + PluginTag("System.Int64", TimerIntervalTicks.ToString(CultureInfo.InvariantCulture)) + "\n"
        + PluginTag("System.Int64", TimerTimeLeftTicks.ToString(CultureInfo.InvariantCulture)) + "\n"
        + PluginTag("sensor") + "\n"
        + PluginTag("System.Int32", "6") + "\n"
        + PluginTag("System.Double", SensorIntervalSeconds.ToString("R", CultureInfo.InvariantCulture)) + "\n"
        + PluginTag("System.String", SensorName) + "\n"
        + PluginTag("OpenMetaverse.UUID", SensorKey.ToString()) + "\n"
        + PluginTag("System.Int32", SensorType.ToString(CultureInfo.InvariantCulture)) + "\n"
        + PluginTag("System.Single", SensorRange.ToString("R", CultureInfo.InvariantCulture)) + "\n"
        + PluginTag("System.Single", SensorArc.ToString("R", CultureInfo.InvariantCulture)) + "\n"
        + "</Plugins>\n"
        + "<MinEventDelay>" + MinEventDelaySeconds.ToString("R", CultureInfo.InvariantCulture) + "</MinEventDelay>\n"
        + "</ScriptState>\n"
        + "</State>\n";

    /// <summary>
    /// One of the three plugin tags ("listener", "timer", "sensor"), as a string value.
    /// </summary>
    private static string PluginTag(string tag)
        => "<plugin type=\"System.String\">" + tag + "</plugin>";

    /// <summary>
    /// One value <c>&lt;plugin&gt;</c> element of the <c>Plugins</c> list. <c>ReadXTypedValue</c>
    /// resolves <paramref name="type"/> through <c>Type.GetType</c> and the allow-list at
    /// XMRInstCtor.cs 1179-1235, which admits the CLR primitives this document uses (bool, int,
    /// long, double, float, string) beside the <c>OpenMetaverse.UUID</c> special case.
    /// </summary>
    private static string PluginTag(string type, string text)
        => "<plugin type=\"" + type + "\">" + text + "</plugin>";

    /// <summary>
    /// P4.19k's recording. One run: the document is carried state, the region places the
    /// script on YEngine, and the run reads back the listeners, the timer, the sensor and the
    /// instance's minimum event delay. The engine name the recording carries is not written
    /// here; <see cref="CarriedScript"/> asks the scene's own script modules which holds the
    /// item, so the name is the region's choice and not a label this tool puts on its own run.
    /// </summary>
    private static string RunPlugins(string revision)
    {
        using var h = new SchedulerHarness(withYEngine: true);
        if (h.YEngine is null)
            throw new InvalidOperationException("the plugins run needs YEngine on the scene");

        string document = PluginsDocument();
        // The instance is handed back through the start so the release below can name the
        // item's plugins on every exit, including one part-way through the start, as the
        // sensor run hands its item back through a reference for the same reason.
        XMRInst instance = null;
        // Set only when the recording itself threw, so the release can quote its own failure
        // beside that exception and never instead of it.
        bool recordingFailed = false;
        try
        {
            StartPluginsScript(h, document, ref instance);
            if (instance is null)
                throw new InvalidOperationException("YEngine holds no instance for the item");

            // The restore is synchronous inside CreateScriptInstances (XMREngine.cs 2021's
            // comment names RegisterInstance -> LoadThreadWork as the synchronous path), so
            // the plugins hold the restored state by the time the run reads them. The wait is
            // a bounded confirmation, not a wait for work: the condition holds on its first
            // check.
            if (!h.PumpUntil(() => PluginsRestored(h), Cap))
                throw new InvalidOperationException("the plugins run never saw the restored state: " + DiagnosePlugins(h));

            (string engine, bool running) = CarriedScript(h, PluginsItem);
            RequirePlugins(running, "the document's Running flag did not start the script");
            string state = StateName(instance);
            if (state != "default")
                throw new InvalidOperationException(
                    "script oracle plugins run: the restored state is " + state);

            return RecordPlugins(h, revision, engine, instance, state, running, document);
        }
        catch
        {
            recordingFailed = true;
            throw;
        }
        finally
        {
            // The timer and the sensor are an hour out, so the pin's process-wide command
            // handler cannot fire them, and the listeners die with the scene; the release is
            // still run on every exit so a later run of the same process never inherits this
            // item's plugins. A recording that succeeded and still left one behind is not a
            // warning: generate would write the fixture and exit 0 over a plugin the pin's
            // pump still owns, so that failure fails the run too, as the sensor run's does.
            if (instance is not null)
            {
                Exception release = ReleasePlugins(h, instance.m_LocalID);
                if (release != null)
                {
                    Console.Error.WriteLine("script oracle: the plugins cleanup failed: " + release);
                    if (!recordingFailed)
                        throw new InvalidOperationException(
                            "the plugins cleanup failed, so the run holds a plugin the pin's pump still owns",
                            release);
                }
            }
        }
    }

    /// <summary>
    /// Write the document as this engine's carried state, add the item, and let the region
    /// place and start the script. <c>SetXMLState</c> writes the <c>.state</c> file the
    /// region's saved-state lookup then finds, so it goes first (as the variables run does).
    /// The started instance is handed back through <paramref name="instance"/> as soon as
    /// <c>CreateScriptInstances</c> has created it, so the caller can release the item's
    /// plugins even when the count check or the resume below throws.
    /// </summary>
    private static void StartPluginsScript(SchedulerHarness h, string document, ref XMRInst instance)
    {
        if (!h.YEngine.SetXMLState(PluginsItem, document))
            throw new InvalidOperationException("YEngine.SetXMLState refused the plugins document");
        TaskInventoryHelpers.AddScript(
            h.Scene.AssetService, h.Prim, PluginsItem, PluginsAsset, "plugins", PluginsScript);
        int started = h.Prim.ParentGroup.CreateScriptInstances(0, false, PhloxEngineName, 0);
        // CreateScriptInstances instantiates synchronously (XMREngine.cs 2021's RegisterInstance
        // -> LoadThreadWork), so the instance and its plugins exist by here. Capture it before
        // the count check and the resume can throw, so the caller can release them on any exit.
        instance = h.YEngine.GetInstance(PluginsItem);
        RequirePlugins(started == 1, "the region started " + started + " scripts, not one");
        h.Prim.ParentGroup.ResumeScripts();
    }

    /// <summary>Whether the run can yet see the restored listeners, timer and sensor.</summary>
    private static bool PluginsRestored(SchedulerHarness h)
    {
        ScriptTimerPlugin timer = AsyncCommandManager.GetTimerPlugin(h.YEngine);
        SensorRepeatPlugin sensor = AsyncCommandManager.GetSensorRepeatPlugin(h.YEngine);
        return h.WorldComm.GetSerializationData(PluginsItem).Length == 14
            && timer != null && timer.GetTimersInfo().Count(t => t.itemID == PluginsItem) == 1
            && sensor != null && sensor.GetSensorInfo().Count(s => s.itemID == PluginsItem) == 1;
    }

    /// <summary>The recording's body, read from the engine's own state after the restore.</summary>
    private static string RecordPlugins(
        SchedulerHarness h, string revision, string engine, XMRInst instance,
        string state, bool running, string document)
    {
        // The listeners, in handle order so the recording does not depend on the channel
        // dictionary's enumeration order. Each is the 7-item record WorldCommModule's own
        // serializer reads back off the restored ListenerInfo (WorldCommModule.cs 1052-1064).
        object[] raw = h.WorldComm.GetSerializationData(PluginsItem);
        var listens = new List<object[]>();
        for (int i = 0; i + 6 < raw.Length; i += 7)
            listens.Add(new[] { raw[i], raw[i + 1], raw[i + 2], raw[i + 3], raw[i + 4], raw[i + 5], raw[i + 6] });
        listens.Sort((a, b) => Convert.ToInt32(a[1], CultureInfo.InvariantCulture)
            .CompareTo(Convert.ToInt32(b[1], CultureInfo.InvariantCulture)));
        RequirePlugins(listens.Count == 2, "the restore holds " + listens.Count + " listeners, not two");

        // The timer and the sensor, the pin's own accessors for the shared plugins.
        ScriptTimerPlugin timer = AsyncCommandManager.GetTimerPlugin(h.YEngine)
            ?? throw new InvalidOperationException("the timer plugin is not registered for YEngine");
        SensorRepeatPlugin sensor = AsyncCommandManager.GetSensorRepeatPlugin(h.YEngine)
            ?? throw new InvalidOperationException("the sensor plugin is not registered for YEngine");
        List<ScriptTimerPlugin.TimerInfo> timers = timer.GetTimersInfo().Where(t => t.itemID == PluginsItem).ToList();
        List<SensorRepeatPlugin.SensorInfo> sensors = sensor.GetSensorInfo().Where(s => s.itemID == PluginsItem).ToList();
        RequirePlugins(timers.Count == 1, "the restore holds " + timers.Count + " timers, not one");
        RequirePlugins(sensors.Count == 1, "the restore holds " + sensors.Count + " sensors, not one");
        ScriptTimerPlugin.TimerInfo theTimer = timers[0];
        SensorRepeatPlugin.SensorInfo theSensor = sensors[0];

        // The time left, read at once after the synchronous restore. The requirement is the
        // fixture's stability: the recorded figure is the document's own whole second whenever
        // the elapsed is under half a second, and a loaded host that broke it fails the run
        // rather than writing a fixture that would not reproduce.
        long now = DateTime.UtcNow.Ticks;
        long timeLeft = theTimer.next - now;
        RequirePlugins(Math.Abs(timeLeft - TimerTimeLeftTicks) < TimeSpan.TicksPerSecond / 2,
            "the restored timer's time left is " + timeLeft + " ticks, not within half a second of "
            + TimerTimeLeftTicks);
        long recordedTimeLeft = (long)Math.Round(timeLeft / (double)TimeSpan.TicksPerSecond) * TimeSpan.TicksPerSecond;

        double minEventDelay = instance.MinEventDelay;
        RequirePlugins(minEventDelay == MinEventDelaySeconds,
            "the instance holds a minimum event delay of " + Num(minEventDelay) + ", not " + Num(MinEventDelaySeconds));

        var sb = new StringBuilder();
        Line(sb, "pin " + revision);
        Line(sb, "engine " + engine);
        Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(PluginsScript))));
        Line(sb, "section restore");
        Line(sb, "item " + PluginsItem);
        Line(sb, "asset " + PluginsAsset);
        Line(sb, "requested " + PhloxEngineName);
        Line(sb, "held " + engine);
        Line(sb, "document " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(document))));
        Line(sb, "state " + state);
        Line(sb, "running " + (running ? "true" : "false"));
        Line(sb, "min-event-delay " + Num(minEventDelay));
        Line(sb, "listen-count " + listens.Count.ToString(CultureInfo.InvariantCulture));
        foreach (object[] listen in listens)
        {
            Line(sb, "listen " + Convert.ToInt32(listen[1], CultureInfo.InvariantCulture)
                + " channel " + Convert.ToInt32(listen[2], CultureInfo.InvariantCulture)
                + " name " + Hex(Encoding.UTF8.GetBytes((string)listen[3]))
                + " key " + (UUID)listen[4]
                + " message " + Hex(Encoding.UTF8.GetBytes((string)listen[5]))
                + " active " + ((bool)listen[0] ? "true" : "false")
                + " regex " + Convert.ToInt32(listen[6], CultureInfo.InvariantCulture));
        }
        Line(sb, "timer-count " + timers.Count.ToString(CultureInfo.InvariantCulture));
        Line(sb, "timer interval " + theTimer.interval.ToString(CultureInfo.InvariantCulture)
            + " time-left " + recordedTimeLeft.ToString(CultureInfo.InvariantCulture));
        Line(sb, "sensor-count " + sensors.Count.ToString(CultureInfo.InvariantCulture));
        Line(sb, "sensor interval " + Num(theSensor.interval)
            + " name " + Hex(Encoding.UTF8.GetBytes(theSensor.name))
            + " key " + theSensor.keyID
            + " type " + theSensor.type.ToString(CultureInfo.InvariantCulture)
            + " range " + F(theSensor.range)
            + " arc " + F(theSensor.arc));
        return sb.ToString();
    }

    /// <summary>
    /// The run's release on every exit: the item's listeners, timer and sensor come out of the
    /// shared plugins, so a later run of the same process never inherits them. Never throws;
    /// it hands back what went wrong, or null when the plugins hold nothing for the item
    /// afterwards.
    /// </summary>
    private static Exception ReleasePlugins(SchedulerHarness h, uint localID)
    {
        try
        {
            AsyncCommandManager.RemoveScript(h.YEngine, localID, PluginsItem);
            ScriptTimerPlugin timer = AsyncCommandManager.GetTimerPlugin(h.YEngine);
            SensorRepeatPlugin sensor = AsyncCommandManager.GetSensorRepeatPlugin(h.YEngine);
            int left = (timer?.GetTimersInfo().Count(t => t.itemID == PluginsItem) ?? 0)
                + (sensor?.GetSensorInfo().Count(s => s.itemID == PluginsItem) ?? 0);
            RequirePlugins(left == 0, "the cleanup left " + left + " plugins held");
            return h.WorldComm.GetSerializationData(PluginsItem).Length == 0
                ? null
                : new InvalidOperationException("a listener survived the cleanup");
        }
        catch (Exception e)
        {
            return e;
        }
    }

    private static string DiagnosePlugins(SchedulerHarness h)
    {
        var sb = new StringBuilder(" listeners ").Append(h.WorldComm.GetSerializationData(PluginsItem).Length);
        ScriptTimerPlugin timer = AsyncCommandManager.GetTimerPlugin(h.YEngine);
        SensorRepeatPlugin sensor = AsyncCommandManager.GetSensorRepeatPlugin(h.YEngine);
        sb.Append(" timers ").Append(timer?.GetTimersInfo().Count(t => t.itemID == PluginsItem) ?? -1);
        sb.Append(" sensors ").Append(sensor?.GetSensorInfo().Count(s => s.itemID == PluginsItem) ?? -1);
        sb.Append(" said [").Append(string.Join(" | ", h.Said)).Append(']');
        return sb.ToString();
    }

    private static void RequirePlugins(bool ok, string problem)
    {
        if (!ok) throw new InvalidOperationException("script oracle plugins run: " + problem);
    }
}