// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// variables.txt: P4.19i's <Variables> globals recording (Q265), and the one run
// that needs YEngine on the scene whatever --yengine asked for. The tool builds a
// <State Engine="XEngine"> document carrying a <Variables> node with one
// <Variable> per entry, hands it to YEngine.SetXMLState, which writes its inner
// <ScriptState> as the item's .state file, adds the script to the prim and starts
// it with the shipped default engine; the region places the script on YEngine
// because YEngine holds that file and Phlox, the shipped default, holds no row for
// the item. The recording's first three lines are the pin, the engine the restore
// section ended up on and the SHA-256 of variables.lsl; each of its two sections
// (restore, stopped) then carries: item and asset, the engine the run asked
// CreateScriptInstances for beside the engine the scene's script modules report
// holding the item, the SHA-256 of the document it was fed, the state name and
// running flag the reader took, then in document order one line per entry the
// engine holds - "global <name> <lsl type> <array> <value>" - or one "refused
// <name> <lsl type> <why>" line for the two entries that cannot land, then, for
// the running script, the "said" lines it spoke on channel 0 and "state-entry
// none", and for the stopped script "said-count 0" and "state-entry none".
// variables.lsl is the script; variables.xml and variables-stopped.xml the two
// documents, the same one with Running true and false.

namespace Ferroan.ScriptOracle;

using IScriptModule = OpenSim.Region.Framework.Interfaces.IScriptModule;
using XMRInst = OpenSim.Region.ScriptEngine.Yengine.XMRInstance;

internal static partial class Program
{
    private sealed class VariablesSet : RecordingSet
    {
        public override string Name => "variables";

        // The yengine flag does not reach this set: it stands YEngine up on its
        // own harness whatever the command line asked for, because the run is of
        // YEngine's reader, so its files are the same under --yengine as without.
        public override string Record(string revision, bool yengine) => RunVariables(revision);

        public override IEnumerable<(string Name, string Text)> Inputs =>
            new[]
            {
                ("variables.lsl", VariablesScript),
                ("variables.xml", VariablesDocument(VariablesItem, VariablesAsset, true)),
                ("variables-stopped.xml", VariablesDocument(VariablesStoppedItem, VariablesStoppedAsset, false)),
            };
    }

    // ── <Variables> globals (P4.19i) ──────────────────────────────────────────

    // The type names a <Variable>'s 'type' attribute can carry. ReadXTypedValue takes that
    // attribute as a .NET type name: Type.GetType first, then the same name qualified with
    // OpenSim.Region.ScriptEngine.Shared, and IsAllowedXStateType decides what it will build
    // (XMRInstCtor.cs 1188-1219). The seven LSL_Types members are nested in LSL_Types, so
    // the attribute has to carry both the namespace and the '+' that marks the nesting:
    // 'OpenSim.Region.ScriptEngine.Shared.LSL_Types+LSLInteger' is the one spelling of the
    // seven that resolves. The dotted 'OpenSim.Region.ScriptEngine.Shared.LSL_Types.LSLInteger'
    // and the namespace-less 'LSL_Types+LSLInteger' resolve to nothing under either lookup,
    // so the entry is dropped without a word - and a dropped list *item* leaves a null the
    // pin's List.Size then throws on (LSL_Types.cs 830-831), which fails the whole document
    // rather than one variable (TB279). Nothing at the pin writes this form; GetExecutionState
    // carries a base64 <Snapshot> instead (XMRInstCapture.cs 92-95) - so these are the
    // spellings the reader accepts, and the recording says so.
    //
    // A name that resolves to a bare CLR type is on the allow-list but answers a boxed int,
    // double or string, which none of the 'is LSL_*' tests in the Variables branch take
    // (XMRInstCtor.cs 890-955), so the value is dropped and the global keeps what an earlier
    // entry put there. Only these five LSL types, the 'list' the reader special-cases before
    // any lookup, and 'OpenMetaverse.UUID', which it parses into a UUID the branch takes,
    // land in a global.

    private const string XShared = "OpenSim.Region.ScriptEngine.Shared.LSL_Types+";
    private const string XInteger = XShared + "LSLInteger";
    private const string XFloat = XShared + "LSLFloat";
    private const string XString = XShared + "LSLString";
    private const string XVector = XShared + "Vector3";
    private const string XRotation = XShared + "Quaternion";
    private const string XList = "list";
    private const string XUuid = "OpenMetaverse.UUID";

    /// <summary>
    /// A bare CLR type name: on the reader's allow-list, resolved and converted, and then
    /// dropped because no <c>is LSL_*</c> test in the Variables branch takes a boxed
    /// <c>int</c>. The recording carries it so that a restore which went by name alone, and
    /// so answered 99, would not match.
    /// </summary>
    private const string XBareInt = "System.Int32";

    // The two runs' items and assets, pinned so the documents and the recording reproduce,
    // and the engine the region is asked to default to. Phlox is the shipped default; the
    // carried document is what moves the script to YEngine (Scene.Inventory.cs 176-190).
    // No other set of this tool may pin one of the four: the harness's services are shared
    // by every run of one process, so two runs that pin the same id leave the later run's
    // load reading the earlier run's text — Strings.cs records it happening once, when the
    // strings and kill runs both pinned …5555 and the kill run executed the strings
    // script. This merge round re-pinned the first of them from …6666 and the last from
    // …9999, the ids main's strings and overflow sets hold, and re-recorded the three
    // variables fixtures beside it. The key value below is data the document carries and
    // nothing in the harness reads, so it may repeat the default run's near-viewer id.
    private static readonly UUID VariablesItem = new("00000000-0000-0000-0000-000000006767");
    private static readonly UUID VariablesAsset = new("00000000-0000-0000-0000-000000007777");
    private static readonly UUID VariablesStoppedItem = new("00000000-0000-0000-0000-000000008888");
    private static readonly UUID VariablesStoppedAsset = new("00000000-0000-0000-0000-000000009898");
    private const string VariablesKey = "00000000-0000-0000-0000-000000003333";
    private const string PhloxEngineName = "InWorldz.Phlox";
    private const int ReportedGlobals = 7;

    /// <summary>
    /// P4.19i's script: one global of each LSL type the reader restores, a second state so
    /// the restored state name is not the default one, and a <c>state_entry</c> in each
    /// whose marker the recording must not carry. <c>changed</c> is the event a running
    /// script gets at a region start (XMRInstCtor.cs 396-421 posts it for
    /// StateSource.RegionStart, IScriptInstance.cs 37-46), so it reports every global: what
    /// the engine restored is what the running script observes (Q8).
    /// </summary>
    private const string VariablesScript =
        "integer gi;\n"
        + "float gf;\n"
        + "string gs;\n"
        + "key gk;\n"
        + "vector gv;\n"
        + "rotation gr;\n"
        + "list gl;\n"
        + "\n"
        + "report(string where)\n"
        + "{\n"
        + "    llSay(0, where + \" gi \" + (string)gi);\n"
        + "    llSay(0, where + \" gf \" + (string)gf);\n"
        + "    llSay(0, where + \" gs \" + (string)gs);\n"
        + "    llSay(0, where + \" gk \" + (string)gk);\n"
        + "    llSay(0, where + \" gv \" + (string)gv);\n"
        + "    llSay(0, where + \" gr \" + (string)gr);\n"
        + "    llSay(0, where + \" gl \" + llDumpList2String(gl, \"|\"));\n"
        + "}\n"
        + "\n"
        + "default\n"
        + "{\n"
        + "    state_entry() { llSay(0, \"entry\"); }\n"
        + "    changed(integer n) { report(\"default\"); }\n"
        + "}\n"
        + "\n"
        + "state two\n"
        + "{\n"
        + "    state_entry() { llSay(0, \"entry two\"); }\n"
        + "    changed(integer n) { report(\"two\"); }\n"
        + "}\n";

    /// <summary>
    /// One <c>&lt;Variable&gt;</c> element of the document: the global name it asks for, the
    /// LSL type of that global in <c>variables.lsl</c>, the <c>type</c> attribute, and the
    /// element's text — or, when <see cref="Items"/> is null, the list's items, each with a
    /// <c>type</c> of its own and no text of its own.
    /// </summary>
    private sealed record XEntry(string Name, string Lsl, string Type, string Text, (string Type, string Text)[] Items);

    /// <summary>
    /// The <c>&lt;Variable&gt;</c> elements the document carries, in order. The first seven
    /// are the script's globals, one per LSL type. The last two are the refusals the
    /// recording has to show: <c>ghost</c> is no global of this script, so its name has no
    /// slot in any array, and the second <c>gi</c> carries a bare CLR type, which the reader
    /// allows but answers a boxed <c>int</c> that no <c>is LSL_*</c> test takes. Neither
    /// reaches a global, so <c>gi</c> is left at the 7 the first entry put there and an
    /// implementation that restored by name alone would answer 99.
    /// </summary>
    private static readonly XEntry[] VariablesEntries =
    {
        new("gi", "integer", XInteger, "7", null),
        new("gf", "float", XFloat, "2.5", null),
        new("gs", "string", XString, "hello world", null),
        new("gk", "key", XUuid, VariablesKey, null),
        new("gv", "vector", XVector, "<1.5, 2.5, 3.5>", null),
        new("gr", "rotation", XRotation, "<0, 0, 0.707107, 0.707107>", null),
        new("gl", "list", XList, null, new[] { (XInteger, "1"), (XString, "two") }),
        new("ghost", "integer", XInteger, "5", null),
        new("gi", "integer", XBareInt, "99", null),
    };

    /// <summary>
    /// The document the reader takes. The outer element says <c>Engine="XEngine"</c>, or
    /// YEngine's <c>SetXMLState</c> never sees it (XMREngine.cs 1176-1229); the inner
    /// <c>ScriptState</c> carries no <c>Engine</c> attribute and a <c>Variables</c> child,
    /// which is the pair that sends <c>LoadScriptState</c> to <c>processXstate</c>
    /// (XMRInstCtor.cs 617-626). The switch reads State, Running and Variables here and no
    /// others: Queue, Plugins, Permissions, MinEventDelay and ExperienceKey are P4.19j,
    /// P4.19k and P4.19l, and there is no start element (PHASE4-SCRIPTING.md, section 4).
    /// </summary>
    private static string VariablesDocument(UUID item, UUID asset, bool running)
    {
        var sb = new StringBuilder();
        sb.Append("<State Engine=\"XEngine\" UUID=\"").Append(item).Append("\" Asset=\"")
            .Append(asset).Append("\">\n");
        sb.Append("<ScriptState>\n");
        sb.Append("<State>two</State>\n");
        sb.Append("<Running>").Append(running ? "true" : "false").Append("</Running>\n");
        sb.Append("<Variables>\n");
        foreach (XEntry entry in VariablesEntries)
        {
            sb.Append("<Variable name=\"").Append(entry.Name).Append("\" type=\"")
                .Append(entry.Type).Append("\">");
            if (entry.Items is null)
                sb.Append(XmlText(entry.Text));
            else
                foreach ((string type, string text) in entry.Items)
                    sb.Append("<Item type=\"").Append(type).Append("\">")
                        .Append(XmlText(text)).Append("</Item>");
            sb.Append("</Variable>\n");
        }
        sb.Append("</Variables>\n");
        sb.Append("</ScriptState>\n");
        sb.Append("</State>\n");
        return sb.ToString();
    }

    /// <summary>
    /// Escape a text node. The vector and rotation values carry the angle brackets of an LSL
    /// literal, so this is not decorative.
    /// </summary>
    private static string XmlText(string text) => text
        .Replace("&", "&amp;")
        .Replace("<", "&lt;")
        .Replace(">", "&gt;");

    /// <summary>
    /// P4.19i's recording, and the one run that needs YEngine on the scene whatever the
    /// command line asked for: <c>processXstate</c> is YEngine's reader
    /// (XMRInstCtor.cs 800-1147). The engine name the recording carries is not written here. Each
    /// section takes it from <see cref="CarriedScript"/>, which asks the scene's own script modules
    /// which of them holds the item; that call throws unless exactly one module holds it and that
    /// module is the engine whose reader the run then reads, so the name is the region's choice
    /// and not a label this tool puts on its own run.
    /// </summary>
    private static string RunVariables(string revision)
    {
        Section[] sections = { RunVariablesRestore(), RunVariablesStopped() };

        var sb = new StringBuilder();
        Line(sb, "pin " + revision);
        Line(sb, "engine " + sections[0].Engine);
        Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(VariablesScript))));
        foreach (Section section in sections) sb.Append(section.Body);
        return sb.ToString();
    }

    /// <summary>
    /// The restored run. The document is carried state, so the region places the script on
    /// the engine that has it: Phlox is the shipped default and holds no row for the item,
    /// and YEngine holds the <c>.state</c> file <c>SetXMLState</c> wrote
    /// (SceneObjectPartInventory.cs 553-556, Scene.Inventory.cs 176-190). Nothing here asks
    /// for YEngine by name, so the document alone is what moved the script, and the recording
    /// carries both ends of that: the engine the run asked <c>CreateScriptInstances</c> for and
    /// the engine <see cref="CarriedScript"/> found holding the item afterwards.
    /// </summary>
    private static Section RunVariablesRestore()
    {
        using var h = VariablesHarness();
        string document = VariablesDocument(VariablesItem, VariablesAsset, running: true);
        StartCarriedScript(h, VariablesItem, VariablesAsset, document);

        // The region-start changed event of a running script: one line per global.
        if (!h.PumpUntil(() => ScriptLines(h).Length >= ReportedGlobals, Cap))
            throw new InvalidOperationException(
                "the restored script never reported: " + string.Join(" | ", h.Said));
        h.PumpFor(TimeSpan.FromMilliseconds(500));

        (string engine, bool running) = CarriedScript(h, VariablesItem);
        RequireVars(running, "the document's Running flag did not start the script");
        XMRInst instance = h.YEngine.GetInstance(VariablesItem);
        if (instance is null)
            throw new InvalidOperationException("YEngine holds no instance for the item");
        string state = StateName(instance);
        if (state != "two")
            throw new InvalidOperationException(
                "script oracle variables run: the restored state is " + state
                + RestoreDiagnostic(h, instance));

        var sb = new StringBuilder();
        Line(sb, "section restore");
        Line(sb, "item " + VariablesItem);
        Line(sb, "asset " + VariablesAsset);
        Line(sb, "requested " + PhloxEngineName);
        Line(sb, "held " + engine);
        Line(sb, "document " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(document))));
        Line(sb, "state " + state);
        Line(sb, "running " + (running ? "true" : "false"));
        int restored = RecordGlobals(sb, instance);

        // What the running script itself sees, which is the value a round trip must not
        // change (Q8). Every line carries the state the document named, and neither
        // state_entry marker is there: the script was restored, not started.
        string[] said = ScriptLines(h);
        RequireVars(said.Length == ReportedGlobals,
            "the restored script said " + said.Length + " lines, not seven");
        RequireVars(said[0] == "two gi 7", "the restored integer is " + said[0]);
        RequireVars(said[1] == "two gf 2.500000", "the restored float is " + said[1]);
        RequireVars(said[2] == "two gs hello world", "the restored string is " + said[2]);
        RequireVars(said[3] == "two gk " + VariablesKey, "the restored key is " + said[3]);
        RequireVars(said[4] == "two gv <1.500000, 2.500000, 3.500000>", "the restored vector is " + said[4]);
        RequireVars(said[5] == "two gr <0.000000, 0.000000, 0.707107, 0.707107>",
            "the restored rotation is " + said[5]);
        RequireVars(said[6] == "two gl 1|two", "the restored list is " + said[6]);
        RequireVars(!h.Said.Contains("entry") && !h.Said.Contains("entry two"),
            "a fresh state_entry ran: " + string.Join(" | ", h.Said));
        RequireVars(restored == ReportedGlobals,
            "the reader restored " + restored + " globals, not seven");
        foreach ((int channel, string message) in h.SaidOn)
        {
            RequireVars(channel == 0, "the restored script said on channel " + channel);
            Line(sb, "said " + message);
        }
        Line(sb, "state-entry none");
        return new Section(engine, sb.ToString());
    }

    /// <summary>
    /// The stopped run: the same document with <c>Running</c> false. The reader still restores
    /// the globals and the state, and <see cref="CarriedScript"/> still finds the item on the
    /// engine the document moved it to, but it is not running, so the region-start event is not
    /// posted (XMRInstCtor.cs 396-421) and the script says nothing.
    /// </summary>
    private static Section RunVariablesStopped()
    {
        using var h = VariablesHarness();
        string document = VariablesDocument(VariablesStoppedItem, VariablesStoppedAsset, running: false);
        StartCarriedScript(h, VariablesStoppedItem, VariablesStoppedAsset, document);
        h.PumpFor(TimeSpan.FromSeconds(2));

        (string engine, bool running) = CarriedScript(h, VariablesStoppedItem);
        RequireVars(!running, "the document's Running false did not stop the script");
        RequireVars(h.Said.Count == 0, "a stopped script said " + string.Join(" | ", h.Said));
        XMRInst instance = h.YEngine.GetInstance(VariablesStoppedItem);
        if (instance is null)
            throw new InvalidOperationException("YEngine holds no instance for the item");
        string state = StateName(instance);
        if (state != "two")
            throw new InvalidOperationException(
                "script oracle variables run: the stopped restore is in " + state
                + RestoreDiagnostic(h, instance));

        var sb = new StringBuilder();
        Line(sb, "section stopped");
        Line(sb, "item " + VariablesStoppedItem);
        Line(sb, "asset " + VariablesStoppedAsset);
        Line(sb, "requested " + PhloxEngineName);
        Line(sb, "held " + engine);
        Line(sb, "document " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(document))));
        Line(sb, "state " + state);
        Line(sb, "running " + (running ? "true" : "false"));
        int restored = RecordGlobals(sb, instance);
        RequireVars(restored == ReportedGlobals,
            "the stopped reader restored " + restored + " globals, not seven");
        Line(sb, "said-count " + h.SaidOn.Count);
        Line(sb, "state-entry none");
        return new Section(engine, sb.ToString());
    }

    /// <summary>
    /// Write the document as this engine's carried state, add the item, and let the region
    /// place and start the script. <c>SetXMLState</c> writes the <c>.state</c> file the
    /// region's saved-state lookup then finds, so it goes first.
    /// </summary>
    private static void StartCarriedScript(
        SchedulerHarness h, UUID item, UUID asset, string document)
    {
        if (!h.YEngine.SetXMLState(item, document))
            throw new InvalidOperationException("YEngine.SetXMLState refused the <Variables> document");
        TaskInventoryHelpers.AddScript(
            h.Scene.AssetService, h.Prim, item, asset, "variables", VariablesScript);
        int started = h.Prim.ParentGroup.CreateScriptInstances(0, false, PhloxEngineName, 0);
        RequireVars(started == 1, "the region started " + started + " scripts, not one");
        h.Prim.ParentGroup.ResumeScripts();
    }

    /// <summary>
    /// Which script engine the region placed the item on, and whether it is running: every script
    /// module registered on the scene, each asked whether it holds the item. That is the region's
    /// own walk (SceneBase.cs 505, and the saved-state lookup in Scene.Inventory.cs 176-190 that
    /// <c>CreateScriptInstance</c> reaches through SceneObjectPartInventory.cs 553-556), so the
    /// name that comes back is the engine the region chose for a script it was asked to put on
    /// <see cref="PhloxEngineName"/>. Exactly one module may hold the item, and it has to be the
    /// engine whose <c>GetInstance</c> the caller then reads: the globals in the recording are
    /// <c>processXstate</c>'s, and an engine that is not YEngine would make them mean nothing.
    /// Asking one engine only, which is what this replaces, cannot show any of that - it answers
    /// "does YEngine have it" whether or not the region had moved the script there.
    /// </summary>
    private static (string Engine, bool Running) CarriedScript(SchedulerHarness h, UUID item)
    {
        string? held = null;
        bool running = false;
        foreach (IScriptModule module in h.Scene.RequestModuleInterfaces<IScriptModule>())
        {
            if (!module.HasScript(item, out bool moduleRunning)) continue;
            RequireVars(held is null, "both " + held + " and " + module.ScriptEngineName
                + " hold the item, so the region did not choose an engine for it");
            held = module.ScriptEngineName;
            running = moduleRunning;
        }
        RequireVars(held is not null, "no script engine on the scene holds the item");
        RequireVars(held == h.YEngine.ScriptEngineName, "the region placed the script on " + held
            + ", not on " + h.YEngine.ScriptEngineName + ", whose reader is the one this run reads");
        return (held!, running);
    }

    private static SchedulerHarness VariablesHarness()
    {
        var h = new SchedulerHarness(withYEngine: true);
        if (h.YEngine is null)
            throw new InvalidOperationException("the <Variables> run needs YEngine on the scene");
        return h;
    }

    /// <summary>
    /// Record what the engine holds for the document's entries, in document order, so the two
    /// refusals are visible beside the seven globals they belong to. <c>no-such-global</c> is
    /// read and not inferred: the name is in none of the compiler's <c>globalVarNames</c>
    /// arrays, so it has no slot. <c>type-not-accepted</c> is derived, and the way to read it
    /// is that the engine holds a value this entry does not carry - for the second <c>gi</c>
    /// it holds the 7 the first entry put there, not the 99 this one asks for. The reader
    /// reports no refusal of its own to record; it drops an entry in silence, which is why
    /// the document is recorded and hashed beside the globals.
    /// </summary>
    private static int RecordGlobals(StringBuilder sb, XMRInst instance)
    {
        int restored = 0;
        foreach (XEntry entry in VariablesEntries)
        {
            (string Array, string Value)? held = RestoredGlobal(instance, entry.Name);
            if (held is null)
            {
                Line(sb, "refused " + entry.Name + " " + entry.Lsl + " no-such-global");
                continue;
            }
            string asked = entry.Items is null
                ? entry.Text
                : string.Join("|", entry.Items.Select(pair => pair.Text));
            if (held.Value.Value != asked)
            {
                Line(sb, "refused " + entry.Name + " " + entry.Lsl + " type-not-accepted");
                continue;
            }
            Line(sb,
                "global " + entry.Name + " " + entry.Lsl + " " + held.Value.Array + " "
                + held.Value.Value);
            restored++;
        }
        return restored;
    }

    /// <summary>
    /// What the engine holds for one global: the array the compiler's slot walk put it in
    /// (the names <c>WriteOutGblAssignment</c> writes, MMRScriptCodeGen.cs 891-899, and
    /// <c>processXstate</c> reads back, XMRInstCtor.cs 836-869) and the value at its index.
    /// Null when the script has no global of that name.
    /// </summary>
    private static (string Array, string Value)? RestoredGlobal(XMRInst instance, string name)
    {
        foreach (KeyValuePair<string, Dictionary<int, string>> array in instance.m_ObjCode.globalVarNames)
            foreach (KeyValuePair<int, string> slot in array.Value)
                if (slot.Value == name)
                    return (array.Key, GlobalText(instance, array.Key, slot.Key));
        return null;
    }

    private static string GlobalText(XMRInst instance, string array, int index)
    {
        object value = array switch
        {
            "iarIntegers" => instance.glblVars.iarIntegers[index],
            "iarFloats" => instance.glblVars.iarFloats[index],
            "iarStrings" => instance.glblVars.iarStrings[index],
            "iarVectors" => instance.glblVars.iarVectors[index],
            "iarRotations" => instance.glblVars.iarRotations[index],
            "iarLists" => instance.glblVars.iarLists[index],
            _ => throw new InvalidOperationException("the global at " + index + " is in " + array),
        };
        return ValueText(value);
    }

    /// <summary>
    /// One held value in the recording's text: an LSL literal for the composites. The three
    /// scalars are structs with conversion operators, not <c>int</c>, <c>double</c> and
    /// <c>string</c> (LSL_Types.cs 2370, 2549, 2949), so a boxed one reaches none of those
    /// arms and is converted here instead.
    /// </summary>
    private static string ValueText(object value) => value switch
    {
        int i => i.ToString(CultureInfo.InvariantCulture),
        double d => Num(d),
        string s => s,
        OpenSim.Region.ScriptEngine.Shared.LSL_Types.LSLInteger i =>
            ((int)i).ToString(CultureInfo.InvariantCulture),
        OpenSim.Region.ScriptEngine.Shared.LSL_Types.LSLFloat f => Num((double)f),
        OpenSim.Region.ScriptEngine.Shared.LSL_Types.LSLString s => (string)s,
        OpenSim.Region.ScriptEngine.Shared.LSL_Types.Vector3 v =>
            "<" + Num(v.x) + ", " + Num(v.y) + ", " + Num(v.z) + ">",
        OpenSim.Region.ScriptEngine.Shared.LSL_Types.Quaternion q =>
            "<" + Num(q.x) + ", " + Num(q.y) + ", " + Num(q.z) + ", " + Num(q.s) + ">",
        OpenSim.Region.ScriptEngine.Shared.LSL_Types.list l => string.Join(
            "|", Enumerable.Range(0, l.Length).Select(index => ValueText(l[index]))),
        _ => throw new InvalidOperationException("the engine holds a " + value.GetType().Name),
    };

    private static string Num(double d) => d.ToString("R", CultureInfo.InvariantCulture);

    private static void RequireVars(bool ok, string problem)
    {
        if (!ok) throw new InvalidOperationException("script oracle variables run: " + problem);
    }

    /// <summary>The state the instance is in, by the compiler's own name table.</summary>
    private static string StateName(XMRInst instance)
    {
        string[] names = instance.m_ObjCode.stateNames;
        return instance.stateCode >= 0 && instance.stateCode < names.Length
            ? names[instance.stateCode]
            : "?" + instance.stateCode;
    }

    /// <summary>
    /// What the run can show about a restore that did not land: the lines the script said,
    /// and the state names the compiler recorded for it. Only ever used in a failure message.
    /// </summary>
    private static string RestoreDiagnostic(SchedulerHarness h, XMRInst instance)
        => " | said [" + string.Join(" | ", h.Said) + "]"
            + " | states [" + string.Join(",", instance.m_ObjCode.stateNames) + "]";
}