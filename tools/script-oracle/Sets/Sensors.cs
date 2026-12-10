// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// sensors.txt: P4.19d's sensors: llSensorRepeat holds one repeater in the
// plugin, a re-arm replaces it and a rate of 0 removes it, and the repeat's own
// sweep posts sensor with one detect record per hit (the near viewer at 10 m is
// the hit, the far viewer out of range) and no_sensor with none when the range
// finds nothing. sensors.lsl holds the script. The sweep runs on the pin's
// process-wide PhloxAsyncCmdHandlerThread, the real pump, so the tool stops
// pumping for the rate second before each wait and the post is wrapped before
// it is delivered; the handler's llSensorRemove ends the repeat and a window
// longer than the rate after it proves no second sweep. Each sweep section
// records the scene presences it swept over - the set doAgentSensor walks, read
// from the scene - and the prim's own position, the read-back of the placed
// part the sweeps' origin; every count, the saved records, the detects, the
// events and the queue are read from the engine's own state, not written from
// the recorder's constants. The run releases its repeaters on every exit,
// success and failure: the harness's Dispose does not unregister the engine
// from the pump, and a surviving repeat would sweep a dead scene until the
// process exits.

using Phlox.ScriptEngine.AsyncCommand.Plugins;

namespace Ferroan.ScriptOracle;

internal static partial class Program
{
    private sealed class SensorsSet : RecordingSet
    {
        public override string Name => "sensors";

        public override string Record(string revision, bool yengine) => RunSensors(revision, yengine);

        public override IEnumerable<(string Name, string Text)> Inputs =>
            new[] { ("sensors.lsl", SensorsScript) };
    }

    // P4.19d: the repeater facts and the two sweeps. state_entry arms a repeat a
    // clock hour out, so no sweep of its own can come while the recorder reads the
    // plugin; the driving lines re-arm it (a replacement), remove it with a rate of
    // 0, then arm the hit repeat (2 s, range 20: the near viewer at 10 m is the one
    // hit) and the miss repeat (2 s, range 2: nothing is that close). Each sweep's
    // handler reports what the event carried and ends the repeat with
    // llSensorRemove, so exactly one sweep posts per phase.
    private const string SensorsScript =
        "default\n{\n    state_entry()\n    {\n"
        + "        llListen(7, \"\", NULL_KEY, \"\");\n"
        + "        llSensorRepeat(\"\", NULL_KEY, AGENT, 20.0, PI, 3600.0);\n"
        + "        llSay(0, \"armed\");\n"
        + "    }\n"
        + "    listen(integer channel, string name, key id, string message)\n    {\n"
        + "        if (message == \"d:rearm\")\n        {\n"
        + "            llSensorRepeat(\"\", NULL_KEY, AGENT, 30.0, PI, 3600.0);\n"
        + "            llSay(0, \"rearmed\");\n        }\n"
        + "        else if (message == \"d:rate0\")\n        {\n"
        + "            llSensorRepeat(\"\", NULL_KEY, AGENT, 20.0, PI, 0.0);\n"
        + "            llSay(0, \"rate0\");\n        }\n"
        + "        else if (message == \"d:hit\")\n        {\n"
        + "            llSensorRepeat(\"\", NULL_KEY, AGENT, 20.0, PI, 2.0);\n"
        + "            llSay(0, \"hit-armed\");\n        }\n"
        + "        else if (message == \"d:miss\")\n        {\n"
        + "            llSensorRepeat(\"\", NULL_KEY, AGENT, 2.0, PI, 2.0);\n"
        + "            llSay(0, \"miss-armed\");\n        }\n"
        + "    }\n"
        + "    sensor(integer number)\n    {\n"
        + "        llSay(0, \"sensor \" + (string)number);\n"
        + "        integer i;\n"
        + "        for (i = 0; i < number; i++)\n"
        + "            llSay(0, \"detect \" + (string)i + \" \" + llDetectedKey(i) + \" \" + llDetectedName(i) + \" \" + (string)llDetectedType(i));\n"
        + "        llSensorRemove();\n"
        + "        llSay(0, \"removed\");\n"
        + "    }\n"
        + "    no_sensor()\n    {\n"
        + "        llSay(0, \"no_sensor\");\n"
        + "        llSensorRemove();\n"
        + "        llSay(0, \"removed\");\n"
        + "    }\n}\n";

    /// <summary>
    /// P4.19d: the repeater the plugin holds and the two sweeps it posts. The
    /// arm, the re-arm and the rate-0 call are read from the plugin itself
    /// (<c>SensorRepeat.RepeatersFor</c> and <c>RepeaterCount</c>, the pin's own
    /// "tests and the leak check" accessors) and from the SensorRepeat record
    /// <c>llSensorRepeat</c> writes into the script's state
    /// (<c>LSLSystemAPI.llSensorRepeat</c>, <c>RuntimeState.MiscAttr.SensorRepeat</c>),
    /// so the recording carries what the engine holds, not the recorder's
    /// constants. The two sweeps are the repeat's own: the process-wide
    /// PhloxAsyncCmdHandlerThread polls <c>CheckSenseRepeaterEvents</c> every
    /// 100 ms and the sweep is a scene query (<c>SensorRepeat.SensorSweep</c>,
    /// <c>doAgentSensor</c>), not a physics cast. The hit repeat (range 20)
    /// finds the near viewer at 10 m and not the far viewer, so the posted
    /// <c>sensor</c> event carries exactly one detect record; the miss repeat
    /// (range 2) finds nothing and posts <c>no_sensor</c> with none. Each
    /// handler ends the repeat with <c>llSensorRemove</c>, and a window longer
    /// than the rate after the removal proves no second sweep posted. Each
    /// sweep is posted from the pin's pump thread, so the recorder stops
    /// pumping for the rate second before each wait: the post waits in the
    /// pending list and the tap wraps it before the first pass delivers it.
    /// Each wait ends at the handler's own "removed" and the tap's completion
    /// record — the scheduler writes the record in the passes after the
    /// handler's last say — and the detect records are the posted event's own
    /// <c>DetectVars</c>, snapshotted by the tap when it first saw the event.
    /// Each sweep section records the scene presences the sweep ran over —
    /// the set <c>doAgentSensor</c> walks, read from the scene — beside what
    /// the sweep posted, so the recording carries the far viewer the range
    /// filtered out and not only the hit the detect names. The run releases
    /// its repeaters on every exit, success and failure: the harness's
    /// Dispose does not unregister the engine from the process-wide pump
    /// (<c>PhloxEngine.Close</c> is empty and <c>AsyncCommandManager.Shutdown</c>
    /// rides <c>RemoveRegion</c>, which the harness never calls), so a failure
    /// after a repeat was armed would leave the pump sweeping a dead scene.
    /// A release that fails therefore fails the run as well — <c>Main</c>
    /// catches it, returns 1 and writes no fixture — unless the recording had
    /// already thrown, in which case the release's own failure is quoted on
    /// stderr beside that exception and never replaces it.
    /// </summary>
    private static string RunSensors(string revision, bool yengine)
    {
        using var h = ResetHarness(yengine);
        UUID item = UUID.Zero;

        // Set only when the recording itself threw, so the release below can
        // quote its own failure beside that exception and never instead of it.
        bool recordingFailed = false;
        try
        {
            return RecordSensors(h, revision, ref item);
        }
        catch
        {
            recordingFailed = true;
            throw;
        }
        finally
        {
            Exception cleanup = ReleaseSensorRepeaters(h, item);
            if (cleanup != null)
            {
                Console.Error.WriteLine("script oracle: the sensor repeater cleanup failed: " + cleanup);

                // A recording that succeeded and still left a repeater armed is
                // not a warning: `generate` would write the fixture and exit 0
                // over a pin process holding a rate-2 repeater on the
                // process-wide pump. The release runs before `using var h`
                // disposes the harness either way.
                if (!recordingFailed)
                {
                    throw new InvalidOperationException(
                        "the sensor repeater cleanup failed, so the run holds a repeater the pin's pump still owns",
                        cleanup);
                }
            }
        }
    }

    /// <summary>
    /// The recording itself. <paramref name="item"/> is the script's id as it
    /// is rez'd, handed back through the reference so <see cref="RunSensors"/>
    /// can release the item's repeaters even when this throws.
    /// </summary>
    private static string RecordSensors(SchedulerHarness h, string revision, ref UUID item)
    {
        var part = new SceneObjectPart(Owner, PrimitiveBaseShape.Default, Vector3.Zero, Quaternion.Identity, Vector3.Zero)
        {
            Name = PrimName,
            UUID = Source,
            Scale = Vector3.One,
        };
        var group = new SceneObjectGroup(part);
        h.Scene.AddNewSceneObject(group, false);
        group.AbsolutePosition = PrimAt;

        // The sweep's origin is the prim's position as the scene holds it:
        // doAgentSensor reads the host's AbsolutePosition live
        // (SensorRepeat.cs), the scene's own read of the placed object, so
        // the recording carries that read-back and not the constant the
        // setter was given. Each sweep's scene capture requires the prim
        // never left it, so the ranges the sweeps filter with are computed
        // against the position the scene held.
        var scenePrim = h.Scene.GetSceneObjectPart(Source);
        Require(scenePrim != null, "the scene does not hold the prim after it was placed");
        Vector3 primAt = scenePrim.AbsolutePosition;

        // The near viewer stands 10 m from the prim, the far viewer away: the
        // range-20 sweep hits the near one and only it, the range-2 sweep nothing.
        Viewer(h, NearId, NearAt);
        Viewer(h, FarId, FarAt);

        item = h.RezScriptInto(part, SensorsScript);
        var tap = new EventTap(h, item);
        SensorRepeat plugin = h.Engine.AsyncCommands.SensorRepeatPlugin;

        // The repeater facts: the arm holds one, the re-arm replaces it, and a
        // rate of 0 removes it. The armed repeat is a clock hour out, so no
        // sweep of its own comes while the recorder reads the plugin.
        if (!tap.PumpUntil(() => tap.Finished(SupportedEventList.Events.STATE_ENTRY) && CountSaid(h, "armed") == 1, Cap))
            throw new InvalidOperationException("the sensor script did not finish state_entry: " + h.Diagnose(item));
        int afterArm = plugin.RepeatersFor(item);
        int heldArm = plugin.RepeaterCount;
        Require(afterArm == 1 && heldArm == 1,
            "the arm holds " + afterArm + " repeaters for the item and " + heldArm + " in all");
        string savedArm = SavedSensorRecord(h, item);

        Drive(h, "d:rearm");
        if (!tap.PumpUntil(() => CountSaid(h, "rearmed") == 1, Cap))
            throw new InvalidOperationException("the re-arm never ran: " + h.Diagnose(item));
        int afterRearm = plugin.RepeatersFor(item);
        int heldRearm = plugin.RepeaterCount;
        Require(afterRearm == 1 && heldRearm == 1,
            "the re-arm left " + afterRearm + " repeaters for the item and " + heldRearm + " in all");
        string savedRearm = SavedSensorRecord(h, item);

        Drive(h, "d:rate0");
        if (!tap.PumpUntil(() => CountSaid(h, "rate0") == 1, Cap))
            throw new InvalidOperationException("the rate-0 call never ran: " + h.Diagnose(item));
        int afterRate0 = plugin.RepeatersFor(item);
        int heldRate0 = plugin.RepeaterCount;
        Require(afterRate0 == 0 && heldRate0 == 0,
            "the rate-0 call left " + afterRate0 + " repeaters for the item and " + heldRate0 + " in all");
        string savedRate0 = SavedSensorRecord(h, item);

        // The hit: the repeat's own sweep, about a rate second after the arm,
        // posts sensor with the one detect record of the near viewer. The sweep
        // is posted from the pin's pump thread, the one thread that is not this
        // tool's, and a post delivered between two of the tool's passes would
        // run its handler before the tap could wrap it — so the tool stops
        // pumping for the rate second: the post waits in the pending list, and
        // the first pass after the sleep scans the list (the tap wraps every
        // event it finds there) before it delivers anything.
        Drive(h, "d:hit");
        if (!tap.PumpUntil(() => CountSaid(h, "hit-armed") == 1, Cap))
            throw new InvalidOperationException("the hit repeat was never armed: " + h.Diagnose(item));
        int hitArmed = plugin.RepeatersFor(item);
        Require(hitArmed == 1, "the hit repeat holds " + hitArmed + " repeaters");
        // Three seconds: the rate is 2 s and the pump polls every 100 ms, so
        // the sweep posts well inside the sleep and never while the tool pumps.
        Thread.Sleep(3000);
        // The wait is the handler's own "removed" and the tap's completion
        // record: the scheduler completes an event — it calls the wrapped
        // Completed the tap records — in the passes after the handler's last
        // say, so a trace read the moment the say appears is read before the
        // engine is done with the event. A miss is a fast, named failure
        // carrying the scene state, never a silent one.
        if (!tap.PumpUntil(() => CountSaid(h, "removed") == 1
                && tap.Finished(SupportedEventList.Events.SENSOR), Cap))
            throw new InvalidOperationException("the hit sweep never posted a recorded sensor event: " + SensorDiagnose(h, tap, item));
        IReadOnlyList<DetectVariables[]> hitSweeps = tap.DetectsOf(SupportedEventList.Events.SENSOR);
        Require(hitSweeps.Count == 1, hitSweeps.Count == 0
            ? "the handler ran but no sensor event was recorded: " + SensorDiagnose(h, tap, item)
            : "the sensor trace holds " + hitSweeps.Count + " events, not one");
        if (hitSweeps[0].Length != 1)
            throw new InvalidOperationException(
                "the sensor event carries " + hitSweeps[0].Length + " detect records, not one per hit");
        DetectVariables detect = hitSweeps[0][0];
        Require(detect.Key == NearId.ToString(), "the detect names " + detect.Key + ", not the near viewer");
        Require(detect.Name == "testfirstname testlastname", "the detect names " + detect.Name);
        Require(detect.Type == 1, "the detect type is " + detect.Type + ", not the agent's 1");
        Require(Vector3.Distance(detect.Pos, NearAt) <= 0.01f,
            "the detect position " + V(detect.Pos) + " is not the near viewer's " + V(NearAt));
        // A window longer than the rate: had the removal failed, the next sweep
        // would have posted here, and the handler would have run again.
        tap.PumpFor(TimeSpan.FromMilliseconds(2500));
        Require(CountSaid(h, "removed") == 1, "the sensor handler ran again after the removal");
        Require(tap.DetectsOf(SupportedEventList.Events.SENSOR).Count == 1,
            "a second sensor event posted after the removal");
        int sensorSweeps = tap.DetectsOf(SupportedEventList.Events.SENSOR).Count;
        Require(plugin.RepeatersFor(item) == 0, "the repeater survived the handler's llSensorRemove");
        // The scene the sweep ran over, as the scene held it: the presence set
        // doAgentSensor walks. Recorded beside what the sweep posted, so the
        // one detect is the range filtering the far viewer out and not a scene
        // the far viewer was never in. The prim's origin comes first: the
        // sweep ran from the position the recording's prim line carries.
        RequirePrimHeld(h, primAt, "hit");
        List<(UUID Id, Vector3 At)> hitScene = ScenePresences(h);

        // The miss: the same repeat path with a range nothing is within, so the
        // sweep posts no_sensor with no detect records. The sleep and the wait
        // are the hit's: the handler's own say and the tap's completion record.
        Drive(h, "d:miss");
        if (!tap.PumpUntil(() => CountSaid(h, "miss-armed") == 1, Cap))
            throw new InvalidOperationException("the miss repeat was never armed: " + h.Diagnose(item));
        int missArmed = plugin.RepeatersFor(item);
        Require(missArmed == 1, "the miss repeat holds " + missArmed + " repeaters");
        Thread.Sleep(3000);
        if (!tap.PumpUntil(() => CountSaid(h, "removed") == 2
                && tap.Finished(SupportedEventList.Events.NO_SENSOR), Cap))
            throw new InvalidOperationException("the miss sweep never posted a recorded no_sensor event: " + SensorDiagnose(h, tap, item));
        IReadOnlyList<DetectVariables[]> missSweeps = tap.DetectsOf(SupportedEventList.Events.NO_SENSOR);
        Require(missSweeps.Count == 1, missSweeps.Count == 0
            ? "the handler ran but no no_sensor event was recorded: " + SensorDiagnose(h, tap, item)
            : "the no_sensor trace holds " + missSweeps.Count + " events, not one");
        Require(missSweeps[0].Length == 0,
            "the no_sensor event carries " + missSweeps[0].Length + " detect records, not none");
        tap.PumpFor(TimeSpan.FromMilliseconds(2500));
        Require(CountSaid(h, "removed") == 2, "the no_sensor handler ran again after the removal");
        Require(tap.DetectsOf(SupportedEventList.Events.NO_SENSOR).Count == 1,
            "a second no_sensor event posted after the removal");
        int missSensorSweeps = tap.DetectsOf(SupportedEventList.Events.NO_SENSOR).Count;
        Require(plugin.RepeatersFor(item) == 0, "the repeater survived the handler's llSensorRemove");
        RequirePrimHeld(h, primAt, "miss");
        List<(UUID Id, Vector3 At)> missScene = ScenePresences(h);

        Require(h.RunStateOf(item) == "Waiting", "the sensor script is " + h.RunStateOf(item));
        int heldEnd = plugin.RepeaterCount;
        Require(heldEnd == 0, "the run left " + heldEnd + " repeaters held");

        var sb = new StringBuilder();
        Line(sb, "pin " + revision);
        Line(sb, "engine " + h.Engine.Name);
        Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(SensorsScript))));
        // The scene's read-back of the prim's position (above), not PrimAt:
        // the sweep's origin, as the scene held it.
        Line(sb, "prim " + PrimName + " " + Source + " owner " + Owner + " at " + V(primAt));
        Line(sb, "viewer near " + NearId + " at " + V(NearAt));
        Line(sb, "viewer far " + FarId + " at " + V(FarAt));
        Line(sb, "section repeater");
        Line(sb, "repeaters after arm " + afterArm);
        Line(sb, "held after arm " + heldArm);
        Line(sb, "saved " + savedArm);
        Line(sb, "repeaters after rearm " + afterRearm);
        Line(sb, "held after rearm " + heldRearm);
        Line(sb, "saved " + savedRearm);
        Line(sb, "repeaters after rate0 " + afterRate0);
        Line(sb, "held after rate0 " + heldRate0);
        Line(sb, "saved " + savedRate0);
        Line(sb, "section sensor");
        Line(sb, "repeaters after hit-armed " + hitArmed);
        Line(sb, "scene " + hitScene.Count);
        foreach (var (id, at) in hitScene) Line(sb, "presence " + id + " at " + V(at));
        Line(sb, "sweeps " + sensorSweeps);
        Line(sb, "detects " + hitSweeps[0].Length);
        for (int d = 0; d < hitSweeps[0].Length; d++)
            Line(sb, "detect " + d + " key " + hitSweeps[0][d].Key
                 + " name " + Hex(Encoding.UTF8.GetBytes(hitSweeps[0][d].Name ?? string.Empty))
                 + " type " + hitSweeps[0][d].Type + " pos " + V(hitSweeps[0][d].Pos));
        Line(sb, "repeaters after removal " + plugin.RepeatersFor(item));
        Line(sb, "section no-sensor");
        Line(sb, "repeaters after miss-armed " + missArmed);
        Line(sb, "scene " + missScene.Count);
        foreach (var (id, at) in missScene) Line(sb, "presence " + id + " at " + V(at));
        Line(sb, "sweeps " + missSensorSweeps);
        Line(sb, "detects " + missSweeps[0].Length);
        Line(sb, "repeaters after removal " + plugin.RepeatersFor(item));
        foreach (string e in tap.Log) Line(sb, "event " + e);
        foreach (var (channel, message) in h.SaidOn) Line(sb, "said " + channel + " " + Hex(Encoding.UTF8.GetBytes(message)));
        Line(sb, "queue " + tap.Queue().Count);
        Line(sb, "repeaters after end " + heldEnd);
        return sb.ToString();
    }

    /// <summary>
    /// The scene presences as the sweep's own query reads them —
    /// <c>doAgentSensor</c> walks <c>World.GetScenePresences</c>
    /// (SensorRepeat.cs) — each one's id and position as the scene holds it,
    /// sorted by id so the recording is stable across runs. The sweep runs
    /// over this set, so each sweep section records it beside what the sweep
    /// posted: the recording carries the far viewer the range filtered out,
    /// and the scene is what the recording says it was, not the recorder's
    /// constants.
    /// </summary>
    private static List<(UUID Id, Vector3 At)> ScenePresences(SchedulerHarness h)
    {
        var presences = new List<(UUID, Vector3)>();
        foreach (ScenePresence p in h.Scene.GetScenePresences())
            presences.Add((p.UUID, p.AbsolutePosition));
        presences.Sort((a, b) => string.CompareOrdinal(a.Item1.ToString(), b.Item1.ToString()));
        return presences;
    }

    /// <summary>
    /// The prim as the scene holds it at sweep time, still at the position the
    /// recording's prim line carries. The sweep's origin is the host's
    /// AbsolutePosition read live when the sweep runs
    /// (<c>doAgentSensor</c>, SensorRepeat.cs), so the recorded origin is only
    /// what the sweep used while the prim never left it.
    /// </summary>
    private static void RequirePrimHeld(SchedulerHarness h, Vector3 primAt, string when)
    {
        var prim = h.Scene.GetSceneObjectPart(Source);
        Require(prim != null && prim.AbsolutePosition == primAt,
            "the prim left its recorded position " + V(primAt) + " before the " + when + " sweep");
    }

    /// <summary>
    /// The run's repeater release, on every exit — success and failure. The
    /// harness's Dispose does not unregister the engine from the process-wide
    /// pump (<c>PhloxEngine.Close</c> is empty and
    /// <c>AsyncCommandManager.Shutdown</c> rides <c>RemoveRegion</c>, which the
    /// harness never calls), so a failure after the hit or the miss repeat was
    /// armed would leave a rate-2 repeater that the pump keeps sweeping a dead
    /// scene with — posting into a disposed scheduler — until the process
    /// exits. The engine's own unload path ends the item's repeats
    /// (<c>AsyncCommandManager.RemoveScript</c> into
    /// <c>SensorRepeat.RemoveScript</c>), and the run then holds none, as the
    /// success path's leak check requires. The release never throws: it hands
    /// back what went wrong, or null when the plugin holds nothing afterwards,
    /// and <see cref="RunSensors"/> decides whether that failure fails the run
    /// or is only quoted beside the recording's own exception.
    /// </summary>
    private static Exception ReleaseSensorRepeaters(SchedulerHarness h, UUID item)
    {
        try
        {
            SensorRepeat plugin = h.Engine.AsyncCommands.SensorRepeatPlugin;
            int held = plugin.RepeaterCount;
            if (held == 0)
                return null;
            plugin.RemoveScript(item);
            held = plugin.RepeaterCount;
            Require(held == 0, "the sensor cleanup left " + held + " repeaters held");
            return null;
        }
        catch (Exception e)
        {
            return e;
        }
    }

    /// <summary>
    /// The SensorRepeat record the arm writes into the script's state
    /// (<c>LSLSystemAPI.llSensorRepeat</c> stores the call's own arguments: name,
    /// id, type, range, arc, rate), as "type T range R arc A rate RT". The name
    /// and the id are required to be the empty name and NULL_KEY the script
    /// passed, so the line carries only the fields the phases change.
    /// </summary>
    private static string SavedSensorRecord(SchedulerHarness h, UUID item)
    {
        object state = h.StateOf(item) ?? throw new InvalidOperationException("the script has no state");
        var misc = (IDictionary)state.GetType().GetField("MiscAttributes")!.GetValue(state)!;
        int attr = (int)RuntimeState.MiscAttr.SensorRepeat;
        if (!misc.Contains(attr))
            throw new InvalidOperationException("the arm left no SensorRepeat record");
        object[] record = (object[])misc[attr]!;
        if (record.Length != 6)
            throw new InvalidOperationException("the SensorRepeat record holds " + record.Length + " values, not six");
        Require((string)record[0] == string.Empty, "the saved name is not the empty name");
        Require((string)record[1] == UUID.Zero.ToString(), "the saved id is not NULL_KEY");
        int type = (int)record[2];
        float range = (float)record[3];
        float arc = (float)record[4];
        float rate = (float)record[5];
        return "type " + type + " range " + F(range) + " arc " + F(arc) + " rate " + F(rate);
    }

    /// <summary>
    /// Everything a failed sensor sweep can be judged by: the whole chat, the
    /// tap's completion log and the hook's call count, and the scene as the
    /// sweep saw it — every presence's id, name, the child, transit, deleted
    /// and god flags <c>doAgentSensor</c> filters on, and its position, beside
    /// the prim's and the plugin's count for the item.
    /// </summary>
    private static string SensorDiagnose(SchedulerHarness h, EventTap tap, UUID item)
    {
        var sb = new StringBuilder();
        sb.Append("said [");
        bool first = true;
        foreach (var (channel, message) in h.SaidOn)
        {
            sb.Append(first ? string.Empty : ", ");
            first = false;
            sb.Append(channel).Append(':').Append(message);
        }
        sb.Append("] hookCalls ").Append(tap.HookCalls);
        sb.Append(" tapEvents [").Append(string.Join(", ", tap.Log)).Append(']');
        sb.Append(" saw [").Append(string.Join(", ", tap.Saw)).Append(']');
        sb.Append(" pending:").Append(tap.PendingDump());
        sb.Append(' ').Append(MasterState(h));
        sb.Append(" runState ").Append(h.RunStateOf(item));
        var prim = h.Scene.GetSceneObjectPart(Source);
        sb.Append(" prim ").Append(prim is null ? "MISSING" : V(prim.AbsolutePosition));
        sb.Append(" repeaters ").Append(h.Engine.AsyncCommands.SensorRepeatPlugin.RepeatersFor(item));
        foreach (var p in h.Scene.GetScenePresences())
            sb.Append(" presence ").Append(p.UUID)
              .Append(" name ").Append(p.Name)
              .Append(" child ").Append(p.IsChildAgent)
              .Append(" transit ").Append(p.IsInTransit)
              .Append(" deleted ").Append(p.IsDeleted)
              .Append(" god ").Append(p.IsGod)
              .Append(" at ").Append(V(p.AbsolutePosition));
        return sb.ToString();
    }

    /// <summary>
    /// The master scheduler's thread state. It is the one engine thread that pumps both
    /// schedulers besides the recorder, and the harness stops it (the pin's
    /// SchedulerHarness keeps it only for a test that asks); a failure quotes it, because a
    /// live master thread would deliver and complete a posted event between the recorder's
    /// passes, on a thread the tap's scans never run on.
    /// </summary>
    private static string MasterState(SchedulerHarness h)
    {
        object ms = h.Engine.GetType()
            .GetField("m_MasterScheduler", BindingFlags.NonPublic | BindingFlags.Instance)
            ?.GetValue(h.Engine);
        if (ms == null) return "master none";
        Type t = ms.GetType();
        object stop = t.GetField("m_Stop", BindingFlags.NonPublic | BindingFlags.Instance)?.GetValue(ms);
        Thread thread = t.GetField("m_Thread", BindingFlags.NonPublic | BindingFlags.Instance)?.GetValue(ms) as Thread;
        bool alive = thread != null && thread.IsAlive;
        return "master stop=" + stop + " alive=" + alive
               + (alive ? " " + (thread!.Name ?? "tid" + thread.ManagedThreadId) : string.Empty);
    }
}
