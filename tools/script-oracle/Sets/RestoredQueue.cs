// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// restoredqueue.txt: P4.19j's restored-queue recording (Q266), and the second run that needs
// YEngine on the scene whatever --yengine asked for. The Queue child of the pin's processXstate
// (XMRInstCtor.cs 959-1050) is YEngine's reader of the hypergrid <Variables> form, and the run
// is of what that reader leaves on the instance's own queue: the events in the document's order
// and their detect records, including an empty detect array.
//
// The tool builds a <State Engine="XEngine"> document carrying a <Queue> node with five events,
// hands it to YEngine.SetXMLState, which writes its inner <ScriptState> as the item's .state
// file, adds the script to the prim and starts it with the shipped default engine; the region
// moves the script to YEngine because YEngine holds that file and Phlox, the shipped default,
// holds no row for the item (SceneObjectPartInventory.cs 553-556, Scene.Inventory.cs 176-190).
// Nothing in the run asks for YEngine by name, so the recording carries both ends of that move
// the way the variables run does: the engine the run asked CreateScriptInstances for, and the
// engine the scene's own IScriptModule.HasScript walk reports for the item afterwards.
//
// The recording's first three lines are the pin, the engine the stopped section ended up on and
// the SHA-256 of restoredqueue.lsl, space separated as in variables.txt. Then one
// "section <name>" line per section - a space, as in the other sets - and every line inside a
// section is its keyword, a tab,
// and then tab-separated fields - the values carry spaces, in the vector text and in a detect
// record's name - so the two sections read the same way:
//
//   item, asset, requested, held, document, state, running   the run's own ends and the document's hash
//   state-entry                                              "none": the harness's verdict that a fresh
//                                                            state_entry said nothing - the run fails if
//                                                            one did, so the line cannot read another value
//   dequeued                                                 m_InstEHEvent, the count the run loop keeps
//                                                            of the events it took off the queue (XMRInstRun.cs 394)
//   queue                                                    the length of the instance's own m_EventQueue
//
//   stopped (Running false, so m_Running is false, the constructor posts no region-start event
//   (XMRInstCtor.cs 394) and RunOne returns SUSPENDED before it looks at the queue
//   (XMRInstRun.cs 294-298)) carries the reader's work with no run loop in between:
//
//   qevent   index, event name, parameter count, detect count, and which of the three shapes the
//            document gave it - a <Detected> element with children, an empty <Detected/> element,
//            or no <Detected> element at all
//   qparam   event index, the type the reader answered for the parameter and its text, both read
//            back off the instance's own queue and each asserted against the document's attribute
//   qdetect  event index, record index, then the ten fields the reader assigns at
//            XMRInstCtor.cs 1028-1038, in that order: key, offset, link number, group, name,
//            owner, position, rotation, type, velocity
//   qtouch   the six surface-touch fields this reader does not assign and the DetectParams
//            constructor leaves at their defaults (ST, normal, binormal, position, UV, face)
//   said-count                                             zero: nothing ran
//
//   running (Running true) carries no queue listing, because by the time CreateScriptInstances
//   returns the engine has appended its own region-start changed to what the reader left and the
//   run thread may already be taking events off: a listing read there would be a race, and the
//   stopped section above is the one that reads the reader's work. It carries "dequeued" and
//   "queue" as the run left them and the "said" lines the script spoke on channel 0 in the
//   order it spoke them. Each delivered event says one "<event> <params> detect <n>" line and,
//   per detect record, one "<event> rec <i> ..." line reading the record through the real
//   llDetected* getters, so what the script can observe is in the file beside what the stopped
//   section shows the queue holding.
//
// The five events are the row's cases, and not ones the engine would itself have written:
// nothing at the pin writes this form, which is why the variables run records the spellings the
// reader accepts rather than a capture. Their order is the document's and not alphabetical, and
// their detect counts are 2, 0, 3, 0 and 1, so a reader that sorted the queue, that dropped an
// event, or that filled an empty detect array with a default record would not produce this:
//
//   1 touch_start  one integer parameter, two detect records, a handler
//   2 no_sensor    no parameters, an empty <Detected/> element, a handler
//   3 sensor       one integer parameter, three detect records, a handler
//   4 on_rez       one integer parameter, no <Detected> element at all, a handler
//   5 timer        no parameters, one detect record, and NO handler in the script
//
// The last is the filter case. The reader adds an event to the queue without asking whether the
// state has a handler for it (XMRInstCtor.cs 1045-1048), and the run loop takes it off the queue
// and starts no handler for it when the state's table has no entry for the code
// (XMRInstRun.cs 348-395, and StartEventHandler's own test at 479-480, which returns null for a
// code the current state has no handler for). So "dequeued" in the running section counts six
// events - the five restored plus the region-start changed - while the script's lines carry four
// restored events and that changed one, and the stopped section's queue carries all five. An
// implementation that restored only the events the state has handlers for would match the
// running section's silence and not the stopped section's queue; this is the case that tells the
// two apart.
//
// The detect records are not distinct in every field, and every place where they are not is
// named here rather than left for a reader to assume away. `Name`, `Offset` and `Position` are
// distinct across all six, so no two records are alike, and a record that lost a field, two
// records that swapped places or a field read from the wrong event would not match on those.
// The other seven are not distinct across all six. `Group` and `Owner` are one constant each -
// `DetectGroup` and `DetectOwner` above - in all six, because the scenario has one group and one
// owner, so a record whose group or owner was read from another event would still match on those
// two fields and is caught only by the rest. `Type` and `LinkNum` are five-valued, the first and
// sixth records both carrying `Type` 1. `Velocity` is five-valued and `Rotation` four, the fifth
// and sixth records sharing `<0, 0, 0>` and `<0, 0, 0, 1>`. `Key` is four-valued, repeating for
// the first and fifth and the second and sixth records, so it separates a record from its
// neighbours but not from every other record. Within a record `LinkNum` and `Type` both read 1 in
// the first, and the fifth's `Offset`, `Position` and `Velocity` all read `<0, 0, 0>`, which is
// the one record where three fields agree.
// The numeric fields are recorded as the engine holds them, and three renderings of the same
// value are in play, so the three are named apart rather than left to one citation. The
// document's text is parsed into the held value by LSL_Types.Vector3's and Quaternion's
// string constructors (LSL_Types.cs 95 and 490), which parse each field with
// double.TryParse and do not normalize, so a well-formed value survives the round trip, a
// malformed one would silently answer a zero vector or an identity rotation - except
// a vector or rotation whose last separator is its final character, which reaches the
// constructors' unguarded range (LSL_Types.cs 152-160 and 573-581) and throws
// ArgumentOutOfRangeException instead, costing the record what an absent attribute
// costs - the whole document for the unguarded read and itself plus every later
// attribute for the guarded ones; the run compares the held value against the
// document's text and would fail on either. What this
// file then writes on the qdetect lines is not that constructor's text: it is this tool's own
// Vec and Quat over Num, the double's round-trip format under the invariant culture, which
// gives the document's own <10.5, 20.25, 30.125> back at itself. The six-decimal
// <10.500000, 20.250000, 30.125000> on the said rec lines is a third, the pin's
// Vector3.ToString and Quaternion.ToString at LSL_Types.cs 178 and 694, which is what the
// script's (string)p cast prints. No two of the three are compared with each other: the
// qdetect lines are asserted against the document's own attributes directly, so this tool's
// rendering has to give the document's text back at itself, and the record lines are asserted
// against the six-decimal rendering.
//
// The surface-touch fields are the constructor's (Helpers.cs 156-164): ST and UV at (-1, -1, 0),
// the normal, binormal and position at zero, and the face at -1. P4.5's detect shape names them
// and P4.13b takes its detect shape from P4.5, so the recording carries them beside the ten.
//
// restoredqueue.lsl is the script; restoredqueue.xml and restoredqueue-stopped.xml the two
// documents, the same one with Running true and false.

namespace Ferroan.ScriptOracle;

using IScriptModule = OpenSim.Region.Framework.Interfaces.IScriptModule;
using XMRInst = OpenSim.Region.ScriptEngine.Yengine.XMRInstance;
using Detect = OpenSim.Region.ScriptEngine.Shared.DetectParams;
using Queued = OpenSim.Region.ScriptEngine.Shared.EventParams;
// The LSL_Types composites, not OpenMetaverse's: the global usings bring OpenMetaverse in, and
// these two names would otherwise read as the wire types.
using LSLQuat = OpenSim.Region.ScriptEngine.Shared.LSL_Types.Quaternion;
using LSLVec = OpenSim.Region.ScriptEngine.Shared.LSL_Types.Vector3;

internal static partial class Program
{
    private sealed class RestoredQueueSet : RecordingSet
    {
        public override string Name => "restoredqueue";

        // The yengine flag does not reach this set: it stands YEngine up on its own harness
        // whatever the command line asked for, because the run is of YEngine's reader, so its
        // files are the same under --yengine as without.
        public override string Record(string revision, bool yengine) => RunRestoredQueue(revision);

        public override IEnumerable<(string Name, string Text)> Inputs =>
            new[]
            {
                ("restoredqueue.lsl", RestoredQueueScript),
                ("restoredqueue.xml", RestoredQueueDocument(RunningItem, RunningAsset, true)),
                ("restoredqueue-stopped.xml", RestoredQueueDocument(StoppedItem, StoppedAsset, false)),
            };
    }

    // ── The restored queue (P4.19j) ────────────────────────────────────────────

    // The type name a <Params> item's 'type' attribute carries is the one the variables run
    // records and the only one of the seven that a parameter needs here: ReadXTypedValue takes
    // the attribute as a .NET type name and resolves it twice, Type.GetType first and then the
    // same name qualified with OpenSim.Region.ScriptEngine.Shared (XMRInstCtor.cs 1188-1227), so
    // the namespace-qualified nested spelling is the one that resolves and a shorter one is
    // dropped in silence. A detect record's vector and rotation fields do not go through it: they
    // are attribute text the reader hands straight to the string constructors (982-983,
    // 1009-1019).
    // The Queue-prefixed names below are this set's own. Every file under Sets/ reopens the
    // same partial Program class, and the variables run already holds XInteger,
    // PhloxEngineName and StateName there, so reusing those three would couple this row's file
    // to that one's private members; the four constants and the helper are cheap to carry.
    private const string QueueXInteger = "OpenSim.Region.ScriptEngine.Shared.LSL_Types+LSLInteger";

    // The two runs' items and assets, pinned so the documents and the recording reproduce, and
    // the engine the region is asked to default to. No other set of this tool may pin one of the
    // four: the harness's services are shared by every run of one process, so two runs that pin
    // the same id leave the later run's load reading the earlier run's text (Strings.cs records
    // it happening once). The variables run holds …6767, …7777, …8888 and …9898, and these four
    // are free of every id any other set pins. The detect keys, the owner and the group below
    // are document data nothing in the harness reads, so they are not inventory ids; they are
    // written out in full anyway so the recording can be read on its own.
    private static readonly UUID RunningItem = new("00000000-0000-0000-0000-000000006a6a");
    private static readonly UUID RunningAsset = new("00000000-0000-0000-0000-000000007c7c");
    private static readonly UUID StoppedItem = new("00000000-0000-0000-0000-000000008c8c");
    private static readonly UUID StoppedAsset = new("00000000-0000-0000-0000-000000009d9d");
    private const string QueuePhloxEngineName = "InWorldz.Phlox";

    // The detect data. The types are DetectParams' own constants (Helpers.cs 97-101) - AGENT 1,
    // ACTIVE 2, PASSIVE 4, SCRIPTED 8 and OS_NPC 0x01000000 - with the last written out in
    // decimal because that is what the reader's int.TryParse answers for it.
    private const string DetectOwner = "00000000-0000-0000-0000-00000000b001";
    private const string DetectGroup = "00000000-0000-0000-0000-00000000c001";

    /// <summary>
    /// P4.19j's script. <c>detects</c> counts the records the event carries by probing
    /// <c>llDetectedName</c>, which answers the empty string past the end of the array
    /// (LSL_Api.cs 1464-1468, through GetDetectParams' own bounds test at XMRInstBackend.cs
    /// 240-247), and then reads every record through the real getters. The probe is on the name
    /// and not on the key because the key's past-the-end answer is the empty string too
    /// (LSL_Api.cs 1470-1474) and a record whose key were zero would then read as the end of the
    /// array; the run asserts every record it writes carries a name. <c>changed</c> is the event a
    /// running script gets at a region start (XMRInstCtor.cs 393-423 posts it for
    /// StateSource.RegionStart, which is 0 in IScriptInstance.cs 37-46, the stateSource
    /// CreateScriptInstances is handed), so it is delivered last and the recording carries that
    /// order. There is no <c>timer()</c> handler here on purpose: the fifth event is restored and
    /// not delivered, and the run asserts the handler really is absent rather than trusting this
    /// comment.
    /// </summary>
    private const string RestoredQueueScript =
        "detects(string what)\n"
        + "{\n"
        + "    integer n = 0;\n"
        + "    while (n < 8 && llDetectedName(n) != \"\")\n"
        + "        n = n + 1;\n"
        + "    llSay(0, what + \" detect \" + (string)n);\n"
        + "    integer i;\n"
        + "    for (i = 0; i < n; i = i + 1)\n"
        + "    {\n"
        + "        vector p = llDetectedPos(i);\n"
        + "        vector v = llDetectedVel(i);\n"
        + "        vector g = llDetectedGrab(i);\n"
        + "        rotation r = llDetectedRot(i);\n"
        + "        llSay(0, what + \" rec \" + (string)i\n"
        + "            + \" key \" + (string)llDetectedKey(i)\n"
        + "            + \" name \" + (string)llDetectedName(i)\n"
        + "            + \" owner \" + (string)llDetectedOwner(i)\n"
        + "            + \" type \" + (string)llDetectedType(i)\n"
        + "            + \" link \" + (string)llDetectedLinkNumber(i)\n"
        + "            + \" pos \" + (string)p\n"
        + "            + \" vel \" + (string)v\n"
        + "            + \" grab \" + (string)g\n"
        + "            + \" rot \" + (string)r);\n"
        + "    }\n"
        + "}\n"
        + "\n"
        + "default\n"
        + "{\n"
        + "    state_entry() { llSay(0, \"entry\"); }\n"
        + "    touch_start(integer count) { detects(\"touch_start \" + (string)count); }\n"
        + "    no_sensor() { detects(\"no_sensor\"); }\n"
        + "    sensor(integer count) { detects(\"sensor \" + (string)count); }\n"
        + "    on_rez(integer start) { detects(\"on_rez \" + (string)start); }\n"
        + "    changed(integer mask) { detects(\"changed \" + (string)mask); }\n"
        + "}\n";

    /// <summary>
    /// One detect record the document carries: the ten fields the reader assigns, in the order it
    /// assigns them (XMRInstCtor.cs 1028-1038). <c>Key</c> is the element's text and the rest are
    /// its attributes. <c>Offset</c> is the <c>pos</c> attribute, which the reader takes before
    /// its own try, and <c>Position</c> is the separate <c>position</c> attribute inside it, so
    /// the two vector fields of one record are different values here and a reader that took one
    /// for the other would not match.
    /// </summary>
    private sealed record XDetect(
        string Key,
        string Offset,
        int LinkNum,
        string Group,
        string Name,
        string Owner,
        string Position,
        string Rotation,
        int Type,
        string Velocity);

    /// <summary>
    /// One queued event the document carries: its <c>event</c> attribute, its <c>Params</c>
    /// children and its <c>Detected</c> children.
    /// </summary>
    private sealed record XQueued(
        string Name,
        (string Type, string Text)[] Params,
        XDetect[] Detects,
        DetectedElement DetectedShape,
        bool ScriptHasHandler);

    private enum DetectedElement
    {
        /// <summary>A <c>&lt;Detected&gt;</c> element carrying records.</summary>
        Present,

        /// <summary>A <c>&lt;Detected/&gt;</c> element with no children.</summary>
        Empty,

        /// <summary>No <c>&lt;Detected&gt;</c> element at all.</summary>
        Absent,
    }

    /// <summary>
    /// The five queued events, in the order the document carries them.
    /// </summary>
    private static readonly XQueued[] RestoredQueueEvents =
    {
        new(
            "touch_start",
            new[] { (QueueXInteger, "3") },
            new[]
            {
                new XDetect(
                    "00000000-0000-0000-0000-00000000a001", "<1.25, 2.5, 3.75>", 1, DetectGroup,
                    "Alpha", DetectOwner, "<10.5, 20.25, 30.125>", "<0, 0, 0.382683, 0.92388>",
                    1, "<-1.5, 0, 2.25>"),
                new XDetect(
                    "00000000-0000-0000-0000-00000000a002", "<4.5, 5.5, 6.5>", 2, DetectGroup,
                    "Beta", DetectOwner, "<40, 50, 60>", "<0, 0, 0, 1>",
                    4, "<0.75, -0.25, 1.5>"),
            },
            DetectedElement.Present,
            ScriptHasHandler: true),
        new(
            "no_sensor",
            Array.Empty<(string Type, string Text)>(),
            Array.Empty<XDetect>(),
            DetectedElement.Empty,
            ScriptHasHandler: true),
        new(
            "sensor",
            new[] { (QueueXInteger, "7") },
            new[]
            {
                new XDetect(
                    "00000000-0000-0000-0000-00000000a003", "<0.5, 0.25, 0.125>", 0, DetectGroup,
                    "Gamma", DetectOwner, "<1, 2, 3>", "<0, 0.707107, 0, 0.707107>",
                    8, "<3, 4, 5>"),
                new XDetect(
                    "00000000-0000-0000-0000-00000000a004", "<7.125, 8.5, 9.25>", 3, DetectGroup,
                    "Delta", DetectOwner, "<7, 8, 9>", "<0, 0, 0.92388, 0.382683>",
                    2, "<-6, -7, -8>"),
                new XDetect(
                    "00000000-0000-0000-0000-00000000a001", "<0, 0, 0>", 1, DetectGroup,
                    "Epsilon", DetectOwner, "<0, 0, 0>", "<0, 0, 0, 1>",
                    16777216, "<0, 0, 0>"),
            },
            DetectedElement.Present,
            ScriptHasHandler: true),
        new(
            "on_rez",
            new[] { (QueueXInteger, "-5") },
            Array.Empty<XDetect>(),
            DetectedElement.Absent,
            ScriptHasHandler: true),
        new(
            "timer",
            Array.Empty<(string Type, string Text)>(),
            new[]
            {
                new XDetect(
                    "00000000-0000-0000-0000-00000000a002", "<2, 2, 2>", 5, DetectGroup,
                    "Zeta", DetectOwner, "<100, 100, 100>", "<0, 0, 0, 1>",
                    1, "<0, 0, 0>"),
            },
            DetectedElement.Present,
            ScriptHasHandler: false),
    };

    /// <summary>
    /// How many channel-0 lines the running section must see before the run is finished: one
    /// "detect n" line and one "rec i" line per record for every restored event the script has a
    /// handler for, plus the region-start <c>changed</c>, which carries the engine's own empty
    /// detect array (XMRInstCtor.cs 450 and <c>zeroDetectParams</c> at XMRInstMain.cs 83).
    /// </summary>
    private static int ExpectedSaidLines
    {
        get
        {
            int lines = 1;
            foreach (XQueued queued in RestoredQueueEvents)
                if (queued.ScriptHasHandler)
                    lines += 1 + queued.Detects.Length;
            return lines;
        }
    }

    /// <summary>
    /// The document the reader takes. The outer element says <c>Engine="XEngine"</c>, or
    /// YEngine's <c>SetXMLState</c> never sees it (XMREngine.cs 1176-1229); the inner
    /// <c>ScriptState</c> carries no <c>Engine</c> attribute and a <c>Variables</c> child, which
    /// is the pair that sends <c>LoadScriptState</c> to <c>processXstate</c>
    /// (XMRInstCtor.cs 617-626). The element is carried empty here: the branch that sends the
    /// document to this reader is the presence of one (621-624), and the switch then reads State,
    /// Running and Queue and no others - Plugins, Permissions, MinEventDelay and ExperienceKey are
    /// P4.19k and P4.19l, and there is no start element (PHASE4-SCRIPTING.md, section 4).
    /// </summary>
    private static string RestoredQueueDocument(UUID item, UUID asset, bool running)
    {
        var sb = new StringBuilder();
        sb.Append("<State Engine=\"XEngine\" UUID=\"").Append(item).Append("\" Asset=\"")
            .Append(asset).Append("\">\n");
        sb.Append("<ScriptState>\n");
        sb.Append("<State>default</State>\n");
        sb.Append("<Running>").Append(running ? "true" : "false").Append("</Running>\n");
        sb.Append("<Variables/>\n");
        sb.Append("<Queue>\n");
        foreach (XQueued queued in RestoredQueueEvents)
        {
            sb.Append("<event event=\"").Append(queued.Name).Append("\">\n");
            if (queued.Params.Length > 0)
            {
                sb.Append("<Params>\n");
                foreach ((string type, string text) in queued.Params)
                    sb.Append("<Item type=\"").Append(type).Append("\">")
                        .Append(XmlText(text)).Append("</Item>\n");
                sb.Append("</Params>\n");
            }
            switch (queued.DetectedShape)
            {
                case DetectedElement.Present:
                    sb.Append("<Detected>\n");
                    foreach (XDetect detect in queued.Detects)
                        sb.Append("<detect pos=\"").Append(XmlText(detect.Offset))
                            .Append("\" linkNum=\"").Append(detect.LinkNum.ToString(CultureInfo.InvariantCulture))
                            .Append("\" group=\"").Append(detect.Group)
                            .Append("\" name=\"").Append(XmlText(detect.Name))
                            .Append("\" owner=\"").Append(detect.Owner)
                            .Append("\" position=\"").Append(XmlText(detect.Position))
                            .Append("\" rotation=\"").Append(XmlText(detect.Rotation))
                            .Append("\" type=\"").Append(detect.Type.ToString(CultureInfo.InvariantCulture))
                            .Append("\" velocity=\"").Append(XmlText(detect.Velocity))
                            .Append("\">").Append(detect.Key).Append("</detect>\n");
                    sb.Append("</Detected>\n");
                    break;
                case DetectedElement.Empty:
                    sb.Append("<Detected/>\n");
                    break;
                case DetectedElement.Absent:
                    break;
            }
            sb.Append("</event>\n");
        }
        sb.Append("</Queue>\n");
        sb.Append("</ScriptState>\n");
        sb.Append("</State>\n");
        return sb.ToString();
    }

    /// <summary>
    /// P4.19j's recording. The engine name the recording carries is not written here: each section
    /// takes it from <see cref="CarriedQueueScript"/>, which asks the scene's own script modules
    /// which of them holds the item, and fails unless exactly one answers and that one is the
    /// engine whose <c>GetInstance</c> the queue is then read from.
    /// </summary>
    private static string RunRestoredQueue(string revision)
    {
        RequireHandlers();
        Section[] sections = { RunStoppedQueue(), RunRunningQueue() };

        var sb = new StringBuilder();
        Line(sb, "pin " + revision);
        Line(sb, "engine " + sections[0].Engine);
        Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(RestoredQueueScript))));
        foreach (Section section in sections) sb.Append(section.Body);
        return sb.ToString();
    }

    /// <summary>
    /// The script's handlers and the document's claims have to agree before the run starts: every
    /// event the script is to deliver has a handler in it, and the fifth has none. Without this
    /// the filter case would rest on a comment, and a typo in the script would silently turn it
    /// into an ordinary delivered event.
    /// </summary>
    private static void RequireHandlers()
    {
        foreach (XQueued queued in RestoredQueueEvents)
        {
            bool declared = DeclaresHandler(queued.Name);
            RequireQueue(declared == queued.ScriptHasHandler,
                "the script " + (declared ? "has" : "has no") + " a " + queued.Name
                + "() handler and the document says it "
                + (queued.ScriptHasHandler ? "has" : "has no") + " one");
            foreach (XDetect detect in queued.Detects)
                RequireQueue(detect.Name.Length > 0,
                    "the " + queued.Name + " detect record the script probes on has no name to probe on");
        }
    }

    /// <summary>
    /// Whether the script declares a handler for an event. The match is at the start of a line and
    /// not anywhere in it: <c>sensor(</c> is a substring of <c>no_sensor()</c>, so a plain
    /// <c>Contains</c> would read the no-sensor handler as declaring both and the row's filter case
    /// would rest on a string that cannot tell the two apart. The replay test asks the same
    /// question of the same source independently, and both answers have to agree with the
    /// document's own claim.
    /// </summary>
    private static bool DeclaresHandler(string name)
    {
        foreach (string line in RestoredQueueScript.Split('\n'))
        {
            string trimmed = line.TrimStart();
            if (trimmed.Length > name.Length
                && trimmed.StartsWith(name, StringComparison.Ordinal)
                && trimmed[name.Length] == '(')
                return true;
        }
        return false;
    }

    /// <summary>
    /// The stopped run, and the one that reads the reader's work directly. <c>Running</c> false
    /// leaves <c>m_Running</c> false (XMRInstCtor.cs 1104), the constructor posts no region-start
    /// event (394), and <c>RunOne</c> returns SUSPENDED before it looks at the queue
    /// (XMRInstRun.cs 294-298), so nothing drains it: what the instance holds when this section
    /// reads it is what <c>processXstate</c> left, with no run loop in between.
    /// </summary>
    private static Section RunStoppedQueue()
    {
        using var h = RestoredQueueHarness();
        string document = RestoredQueueDocument(StoppedItem, StoppedAsset, running: false);
        StartCarriedQueueScript(h, StoppedItem, StoppedAsset, document);
        h.PumpFor(TimeSpan.FromSeconds(2));

        (string engine, bool running) = CarriedQueueScript(h, StoppedItem);
        RequireQueue(!running, "the document's Running false did not stop the script");
        RequireQueue(h.SaidOn.Count == 0, "a stopped script said " + string.Join(" | ", h.Said));
        XMRInst instance = CarriedQueueInstance(h, StoppedItem);
        RequireQueue(QueueStateName(instance) == "default",
            "the stopped restore is in " + QueueStateName(instance));

        List<Queued> queue = ReadQueue(instance);
        RequireQueue(queue.Count == RestoredQueueEvents.Length,
            "the stopped reader left " + queue.Count + " events on the queue, not "
            + RestoredQueueEvents.Length + ": " + QueueNames(queue));
        RequireQueue(instance.m_InstEHEvent == 0,
            "the stopped run loop took " + instance.m_InstEHEvent + " events off the queue");

        var sb = new StringBuilder();
        Line(sb, "section stopped");
        SectionHead(sb, StoppedItem, StoppedAsset, document, engine,
            QueueStateName(instance), running);
        // The verdict, not an observation: the RequireQueue above failed the
        // run if the stopped script said anything, so this can only read none.
        Line(sb, "state-entry\tnone");
        Line(sb, "dequeued\t" + instance.m_InstEHEvent.ToString(CultureInfo.InvariantCulture));
        Line(sb, "queue\t" + queue.Count.ToString(CultureInfo.InvariantCulture));
        RecordQueue(sb, queue);
        Line(sb, "said-count\t" + h.SaidOn.Count.ToString(CultureInfo.InvariantCulture));
        return new Section(engine, sb.ToString());
    }

    /// <summary>
    /// The running run: the same document with <c>Running</c> true, and the one that carries the
    /// delivery rather than the reader's listing. It reads the queue exactly once, after the pump
    /// has reached the run's last said line, and does two things with it: it requires the count it
    /// found to be 0, and it records that count as this section's <c>queue</c> line. What it does
    /// not take is a listing of what the reader left, because by the time
    /// <c>CreateScriptInstances</c> returns the engine has appended its own region-start
    /// <c>changed</c> to that (XMRInstCtor.cs 393-423) and the run thread may already be taking
    /// events off it, so a listing read there would be a race. The stopped section carries the
    /// reader's listing, and this section carries what the run loop did with it: <c>dequeued</c>
    /// counts the five restored events and the changed one, the fifth restored event - the one the
    /// script has no handler for - is taken off the queue and runs nothing, and <c>queue</c> is the
    /// count the single read above returned, held at 0 by the <c>RequireQueue</c> beside it.
    /// </summary>
    private static Section RunRunningQueue()
    {
        using var h = RestoredQueueHarness();
        string document = RestoredQueueDocument(RunningItem, RunningAsset, running: true);
        StartCarriedQueueScript(h, RunningItem, RunningAsset, document);

        XMRInst instance = CarriedQueueInstance(h, RunningItem);
        RequireQueue(QueueStateName(instance) == "default", "the restore is in " + QueueStateName(instance));

        // The last line is the region-start changed's, so waiting for it is waiting for the whole
        // restored queue to have run.
        if (!h.PumpUntil(() => h.SaidOn.Count >= ExpectedSaidLines, Cap))
            throw new InvalidOperationException(
                "the restored queue never finished running: " + string.Join(" | ", h.Said));
        h.PumpFor(TimeSpan.FromMilliseconds(500));

        (string engine, bool running) = CarriedQueueScript(h, RunningItem);
        RequireQueue(running, "the document's Running true did not start the script");
        string[] said = ScriptLines(h);
        RequireQueue(!h.Said.Contains("entry"),
            "a fresh state_entry ran: " + string.Join(" | ", h.Said));

        List<Queued> left = ReadQueue(instance);
        RequireQueue(left.Count == 0, "the run left " + left.Count + " events on the queue");
        RequireQueue(instance.m_InstEHEvent == RestoredQueueEvents.Length + 1,
            "the run loop took " + instance.m_InstEHEvent + " events off the queue, not "
            + (RestoredQueueEvents.Length + 1));

        var sb = new StringBuilder();
        Line(sb, "section running");
        SectionHead(sb, RunningItem, RunningAsset, document, engine,
            QueueStateName(instance), running);
        // The verdict, not an observation: the RequireQueue above failed the
        // run if a fresh state_entry said anything, so this can only read none.
        Line(sb, "state-entry\tnone");
        Line(sb, "dequeued\t" + instance.m_InstEHEvent.ToString(CultureInfo.InvariantCulture));
        Line(sb, "queue\t" + left.Count.ToString(CultureInfo.InvariantCulture));
        foreach ((int channel, string message) in h.SaidOn)
        {
            RequireQueue(channel == 0, "the restored script said on channel " + channel);
            Line(sb, "said\t" + message);
        }
        RequireQueue(said.Length == ExpectedSaidLines,
            "the restored script said " + said.Length + " lines, not " + ExpectedSaidLines);
        return new Section(engine, sb.ToString());
    }

    /// <summary>
    /// The item and asset lines both sections carry, then the engine the run asked for beside the
    /// engine the region placed it on, the document's hash, and the state name and running flag
    /// the reader took.
    /// </summary>
    private static void SectionHead(
        StringBuilder sb,
        UUID item,
        UUID asset,
        string document,
        string engine,
        string state,
        bool running)
    {
        Line(sb, "item\t" + item);
        Line(sb, "asset\t" + asset);
        Line(sb, "requested\t" + QueuePhloxEngineName);
        Line(sb, "held\t" + engine);
        Line(sb, "document\t" + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(document))));
        Line(sb, "state\t" + state);
        Line(sb, "running\t" + (running ? "true" : "false"));
    }

    /// <summary>
    /// Write the document as this engine's carried state, add the item, and let the region place
    /// and start the script. <c>SetXMLState</c> writes the <c>.state</c> file the region's
    /// saved-state lookup then finds, so it goes first.
    /// </summary>
    private static void StartCarriedQueueScript(
        SchedulerHarness h, UUID item, UUID asset, string document)
    {
        if (!h.YEngine.SetXMLState(item, document))
            throw new InvalidOperationException("YEngine.SetXMLState refused the restored-queue document");
        TaskInventoryHelpers.AddScript(
            h.Scene.AssetService, h.Prim, item, asset, "restoredqueue", RestoredQueueScript);
        int started = h.Prim.ParentGroup.CreateScriptInstances(0, false, QueuePhloxEngineName, 0);
        RequireQueue(started == 1, "the region started " + started + " scripts, not one");
        h.Prim.ParentGroup.ResumeScripts();
    }

    /// <summary>
    /// Which script engine the region placed the item on, and whether it is running: every script
    /// module registered on the scene, each asked whether it holds the item. That is the region's
    /// own walk (SceneBase.cs 505, and the saved-state lookup in Scene.Inventory.cs 176-190 that
    /// <c>CreateScriptInstance</c> reaches through SceneObjectPartInventory.cs 553-556), so the
    /// name that comes back is the engine the region chose for a script it was asked to put on
    /// <see cref="PhloxEngineName"/>. Exactly one module may hold the item, and it has to be the
    /// engine whose <c>GetInstance</c> the caller then reads: the queue in the recording is
    /// <c>processXstate</c>'s, and an engine that is not YEngine would make it mean nothing.
    /// </summary>
    private static (string Engine, bool Running) CarriedQueueScript(SchedulerHarness h, UUID item)
    {
        string held = null;
        bool running = false;
        foreach (IScriptModule module in h.Scene.RequestModuleInterfaces<IScriptModule>())
        {
            if (!module.HasScript(item, out bool moduleRunning)) continue;
            RequireQueue(held is null, "both " + held + " and " + module.ScriptEngineName
                + " hold the item, so the region did not choose an engine for it");
            held = module.ScriptEngineName;
            running = moduleRunning;
        }
        RequireQueue(held is not null, "no script engine on the scene holds the item");
        RequireQueue(held == h.YEngine.ScriptEngineName, "the region placed the script on " + held
            + ", not on " + h.YEngine.ScriptEngineName + ", whose reader is the one this run reads");
        return (held!, running);
    }

    private static XMRInst CarriedQueueInstance(SchedulerHarness h, UUID item)
    {
        XMRInst instance = h.YEngine.GetInstance(item);
        if (instance is null)
            throw new InvalidOperationException("YEngine holds no instance for the item");
        return instance;
    }

    private static SchedulerHarness RestoredQueueHarness()
    {
        var h = new SchedulerHarness(withYEngine: true);
        if (h.YEngine is null)
            throw new InvalidOperationException("the restored-queue run needs YEngine on the scene");
        return h;
    }

    /// <summary>
    /// What the engine's queue holds, as text, for a failure message: one entry per event, its
    /// name and its two counts. Only ever used in a failure message.
    /// </summary>
    private static string QueueNames(List<Queued> queue)
    {
        var sb = new StringBuilder();
        foreach (Queued evt in queue)
        {
            if (sb.Length > 0) sb.Append(", ");
            sb.Append(evt.EventName).Append('(')
                .Append((evt.Params?.Length ?? 0).ToString(CultureInfo.InvariantCulture))
                .Append('/').Append((evt.DetectParams?.Length ?? 0).ToString(CultureInfo.InvariantCulture))
                .Append(')');
        }
        return sb.ToString();
    }

    /// <summary>
    /// The instance's own queue, front first, under the lock the engine takes for it
    /// (XMRInstMain.cs 138-142). Read rather than predicted: every line of the recording's queue
    /// comes from here, and so does the count the run compares against the document's.
    /// </summary>
    private static List<Queued> ReadQueue(XMRInst instance)
    {
        var queue = new List<Queued>();
        lock (instance.m_QueueLock)
        {
            foreach (Queued evt in instance.m_EventQueue)
                queue.Add(evt);
        }
        return queue;
    }

    /// <summary>
    /// Write the engine's queue in its own order and check it against the document as it goes: one
    /// <c>qevent</c> line per event, then its <c>qparam</c> lines, then one <c>qdetect</c> line per
    /// detect record, and the one <c>qtouch</c> line for the surface-touch fields the reader leaves
    /// alone. A name, a parameter, a count or a field that is not the document's stops the run
    /// rather than being written, so a recording can only ever carry what the reader restored.
    /// </summary>
    private static void RecordQueue(StringBuilder sb, List<Queued> queue)
    {
        RequireQueue(queue.Count == RestoredQueueEvents.Length,
            "the engine holds " + queue.Count + " events, the document carries "
            + RestoredQueueEvents.Length);
        for (int index = 0; index < queue.Count; index++)
        {
            Queued evt = queue[index];
            XQueued asked = RestoredQueueEvents[index];
            RequireQueue(evt.EventName == asked.Name,
                "event " + (index + 1) + " is " + evt.EventName + ", the document's is " + asked.Name);
            RequireQueue(evt.Params is not null && evt.Params.Length == asked.Params.Length,
                "event " + (index + 1) + " carries "
                + (evt.Params?.Length.ToString(CultureInfo.InvariantCulture) ?? "no") + " parameters, the document's carries "
                + asked.Params.Length);
            RequireQueue(evt.DetectParams is not null && evt.DetectParams.Length == asked.Detects.Length,
                "event " + (index + 1) + " carries "
                + (evt.DetectParams?.Length.ToString(CultureInfo.InvariantCulture) ?? "no")
                + " detect records, the document's carries " + asked.Detects.Length);

            Line(sb, "qevent\t" + (index + 1).ToString(CultureInfo.InvariantCulture)
                + "\t" + evt.EventName
                + "\t" + evt.Params.Length.ToString(CultureInfo.InvariantCulture)
                + "\t" + evt.DetectParams.Length.ToString(CultureInfo.InvariantCulture)
                + "\t" + DetectedText(asked));

            for (int p = 0; p < asked.Params.Length; p++)
            {
                // Both columns are the reader's own answer and not the document's attributes
                // copied beside it. ReadXTypedValue resolves the type attribute twice and returns
                // null when neither resolution lands on the allow-list (XMRInstCtor.cs 1204-1226),
                // so what the document asked for and what the reader produced can differ, and a
                // recording that wrote the attribute would claim a type no engine ever answered.
                // The first RequireQueue is what makes the type column an observation rather than
                // a copy: a reader that answered LSLString for an LSLInteger attribute fails the
                // run here, where the text check alone would not, because ParamText reads both of
                // those as text. The detect loop below already reads the reader's own DetectParams
                // for the same reason.
                string gotType = evt.Params[p]?.GetType().FullName;
                RequireQueue(gotType == asked.Params[p].Type,
                    "event " + (index + 1) + " parameter " + (p + 1) + " is a "
                    + (gotType ?? "null") + ", the document's type attribute is " + asked.Params[p].Type);
                string gotText = ParamText(evt.Params[p]);
                RequireQueue(gotText == asked.Params[p].Text,
                    "event " + (index + 1) + " parameter " + (p + 1) + " is "
                    + gotText + ", the document's is " + asked.Params[p].Text);
                Line(sb, "qparam\t" + (index + 1).ToString(CultureInfo.InvariantCulture)
                    + "\t" + gotType
                    + "\t" + gotText);
            }

            for (int d = 0; d < asked.Detects.Length; d++)
            {
                RequireQueue(SameRecord(evt.DetectParams[d], asked.Detects[d]),
                    "event " + (index + 1) + " record " + (d + 1) + " is not the document's");
                Line(sb, DetectLine(index + 1, d + 1, evt.DetectParams[d]));
            }
        }

        if (queue.Count > 0) Line(sb, TouchLine(queue));
    }

    /// <summary>
    /// The three shapes a document can give an event's detect array, as the recording's word for
    /// it. The reader answers an empty array for all three, and the recording says which the
    /// document carried so the two zeros are not read as one case.
    /// </summary>
    private static string DetectedText(XQueued asked) => asked.DetectedShape switch
    {
        DetectedElement.Present => "present",
        DetectedElement.Empty => "empty-element",
        DetectedElement.Absent => "absent",
        _ => throw new InvalidOperationException("the document carried no detect shape"),
    };

    /// <summary>
    /// One detect record as the recording's line: the event index, the record index, then the ten
    /// fields in the order the reader assigns them (XMRInstCtor.cs 1028-1038). The vectors and the
    /// rotation are written as the engine holds them, at the round-trip text of a double.
    /// </summary>
    private static string DetectLine(int eventIndex, int recordIndex, Detect detect)
        => "qdetect\t" + eventIndex.ToString(CultureInfo.InvariantCulture)
            + "\t" + recordIndex.ToString(CultureInfo.InvariantCulture)
            + "\t" + detect.Key
            + "\t" + Vec(detect.OffsetPos)
            + "\t" + detect.LinkNum.ToString(CultureInfo.InvariantCulture)
            + "\t" + detect.Group
            + "\t" + detect.Name
            + "\t" + detect.Owner
            + "\t" + Vec(detect.Position)
            + "\t" + Quat(detect.Rotation)
            + "\t" + detect.Type.ToString(CultureInfo.InvariantCulture)
            + "\t" + Vec(detect.Velocity);

    /// <summary>
    /// The six surface-touch fields every restored record carries. This reader never assigns them
    /// (XMRInstCtor.cs 1028-1038 assigns the ten above and nothing else), so they are the
    /// constructor's own defaults (Helpers.cs 156-164) for every record. The line is read from the
    /// first record and then proved equal across all of them, because the recording states it as a
    /// property of the queue and not of one record: a reader that began to fill any of the six from
    /// the document would stop the run here rather than leave the first record's values standing in
    /// for the rest. P4.5's detect shape names them and P4.13b takes its detect shape from P4.5, so
    /// the recording carries them beside the ten.
    /// </summary>
    private static string TouchLine(List<Queued> queue)
    {
        Detect[] first = queue[0].DetectParams;
        RequireQueue(first is not null && first.Length > 0,
            "the first restored event carries no detect record to read the surface-touch fields from");
        string want = TouchFields(first[0]);
        for (int index = 0; index < queue.Count; index++)
        {
            Detect[] held = queue[index].DetectParams;
            if (held is null) continue;
            for (int d = 0; d < held.Length; d++)
            {
                RequireQueue(TouchFields(held[d]) == want,
                    "event " + (index + 1) + " record " + (d + 1)
                    + " carries different surface-touch fields from the first restored record's");
            }
        }
        return "qtouch\t" + want;
    }

    /// <summary>One record's six surface-touch fields, in the order the constructor sets them.</summary>
    private static string TouchFields(Detect detect)
        => Vec(detect.TouchST) + "\t" + Vec(detect.TouchNormal)
            + "\t" + Vec(detect.TouchBinormal) + "\t" + Vec(detect.TouchPos)
            + "\t" + Vec(detect.TouchUV)
            + "\t" + detect.TouchFace.ToString(CultureInfo.InvariantCulture);

    /// <summary>
    /// Whether one record the engine holds is the one the document asked for. The UUIDs are
    /// compared as the canonical text the reader's own <c>UUID.TryParse</c> and <c>ToString</c>
    /// produce, the name as the attribute text it copies verbatim, the two integers as integers,
    /// and the four composites as this set's own <c>Vec</c> and <c>Quat</c> render them, each
    /// field printed by <c>Num</c> in the double's round-trip format under the invariant
    /// culture. The pin's constructors are on the far side of that comparison and not in it:
    /// they parse the attribute into the held value (XMRInstCtor.cs 982-983 and 1009-1019,
    /// LSL_Types.cs 95 and 490) and do not normalize, so the held value is the document's
    /// value. <c>Num</c> then prints that double as the shortest text that parses back to it,
    /// which is the document's own text wherever the document carries that text - and is not
    /// the six-decimal text the pin's <c>ToString</c> answers at LSL_Types.cs 178 and 694,
    /// which is a third rendering of the same value and is compared nowhere in this file.
    /// </summary>
    private static bool SameRecord(Detect held, XDetect asked)
        => held.Key.ToString() == asked.Key
            && held.LinkNum == asked.LinkNum
            && held.Group.ToString() == asked.Group
            && held.Name == asked.Name
            && held.Owner.ToString() == asked.Owner
            && Vec(held.Position) == asked.Position
            && Quat(held.Rotation) == asked.Rotation
            && held.Type == asked.Type
            && Vec(held.Velocity) == asked.Velocity
            && Vec(held.OffsetPos) == asked.Offset;

    /// <summary>
    /// A parameter the reader built, as text. <c>ReadXTypedValue</c> answers an <c>LSL_Integer</c>
    /// for the spelling this document uses, and that type carries the number's text through its own
    /// <c>ToString</c> (LSL_Types.cs 2939); anything else is named rather than guessed at, so a
    /// document this set does not carry cannot be recorded as if it were one.
    /// </summary>
    private static string ParamText(object value) => value switch
    {
        OpenSim.Region.ScriptEngine.Shared.LSL_Types.LSLInteger i =>
            ((int)i).ToString(CultureInfo.InvariantCulture),
        OpenSim.Region.ScriptEngine.Shared.LSL_Types.LSLString s => (string)s,
        OpenMetaverse.UUID u => u.ToString(),
        string s => s,
        _ => throw new InvalidOperationException(
            "the reader answered a " + (value?.GetType().Name ?? "null") + " for a parameter"),
    };

    private static string Vec(LSLVec v) => "<" + Num(v.x) + ", " + Num(v.y) + ", " + Num(v.z) + ">";

    private static string Quat(LSLQuat q)
        => "<" + Num(q.x) + ", " + Num(q.y) + ", " + Num(q.z) + ", " + Num(q.s) + ">";

    /// <summary>The state the instance is in, by the compiler's own name table.</summary>
    private static string QueueStateName(XMRInst instance)
    {
        string[] names = instance.m_ObjCode.stateNames;
        return instance.stateCode >= 0 && instance.stateCode < names.Length
            ? names[instance.stateCode]
            : "?" + instance.stateCode;
    }

    private static void RequireQueue(bool ok, string problem)
    {
        if (!ok) throw new InvalidOperationException("script oracle restoredqueue run: " + problem);
    }
}