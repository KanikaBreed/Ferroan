// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// permrestore.txt: P4.19l's restored-permissions recording (Q268). The three
// document sections are runs that need YEngine on the scene whatever --yengine
// asked for: processXstate is YEngine's reader (XMRInstCtor.cs 800-1147), and
// the region places a script on the engine that holds its saved state. The tool
// builds a <State Engine="XEngine"> document carrying an empty <Variables> node
// - the child whose presence sends LoadScriptState to processXstate when the
// inner <ScriptState> carries no Engine attribute of its own (XMRInstCtor.cs
// 617-626) - and a <Permissions granter mask/> element beside it, in the shape
// the pin's own writer emits (XMRInstCapture.cs 127-136), and hands it to
// YEngine.SetXMLState (XMREngine.cs 1176-1229), which writes its inner
// <ScriptState> as the item's .state file. The script is then added to the prim
// and CreateScriptInstances is called with the shipped default engine,
// InWorldz.Phlox, and the region moves it to YEngine because YEngine holds that
// file and Phlox, the shipped default, holds no row for the item
// (SceneObjectPartInventory.cs 553-556, Scene.Inventory.cs 176-190).
//
// The reader's Permissions case (XMRInstCtor.cs 1058-1080) reads the mask
// attribute and parses it, reads the granter attribute only inside
// "if (mask != 0)", and takes the grant only inside "if (!granter.IsZero())";
// permsGranter and permsMask start at the zero key and 0 (814-815), and what
// they hold at the end is assigned to the item unconditionally (1107-1110),
// which persists it (1110). The three sections carry that rule end to end:
// grant (mask PERMISSION_TAKE_CONTROLS with the granter key - both survive),
// empty (mask 0 with a granter key - the mask gate means the granter is not
// read, and nothing survives), and zerogranter (mask PERMISSION_TAKE_CONTROLS
// with the zero key - the granter gate rejects the grant, and nothing
// survives). A missing mask attribute, or a missing granter attribute under a
// non-zero mask, is no refusal of the element: GetNamedItem answers null, the
// .Value read throws, the catch turns it into "Xstate fail decode" (1089) and
// the whole document fails - which is why every document here carries both
// attributes.
//
// Each document section records: item and asset; the engine the run asked
// CreateScriptInstances for beside the engine the scene's script modules report
// holding the item (the region's own walk, SceneBase.cs 505 - the name is the
// region's choice, not a label this tool puts on its own run); the SHA-256 of
// the document it was fed; "perms-granter" and "perms-mask", what the engine's
// item holds after the restore, read from the instance's own m_Item; the two
// "said" lines the restored script spoke on channel 0 in its region-start
// changed event (XMRInstCtor.cs 394-421 posts it for a running script); and
// "state-entry none": the script has a state_entry whose marker is not there,
// because the script was restored, not started.
//
// The fourth section is the empty-mask denial P4.19h recorded, re-recorded so
// this file is the whole of P4.13d's pass rule. YEngine's llTakeControls is a
// silent no-op on an empty mask (LSL_Api.cs 4117-4139), so the denial text can
// only come from Phlox - the engine whose permission flow Ferroan follows, the
// oracle being Phlox (D124) - and from a script the region rezzes fresh: the
// same permrestore.lsl, with the mask empty, whose state_entry calls
// llTakeControls and is denied with the pin's text on DEBUG_CHANNEL
// (LSLSystemAPI.cs 3420-3428, ShoutError 658-662, SlConst.cs 77). The
// region-start changed event then reads the empty mask and the zero key. The
// section carries the engine it ran on, and its said lines read
// "said <channel> <hex of the text>", as permissions.txt's do.
//
// permrestore.lsl is the script all four sections run; permrestore.xml,
// permrestore-empty.xml and permrestore-zerogranter.xml the three documents,
// the same one with the mask and the granter the sections vary.

namespace Ferroan.ScriptOracle;

using IScriptModule = OpenSim.Region.Framework.Interfaces.IScriptModule;
using XMRInst = OpenSim.Region.ScriptEngine.Yengine.XMRInstance;

internal static partial class Program
{
    private sealed class PermrestoreSet : RecordingSet
    {
        public override string Name => "permrestore";

        // The yengine flag does not reach the three document sections: they stand
        // YEngine up on their own harness whatever the command line asked for,
        // because the run is of YEngine's reader. The denial section takes the
        // flag like the permission grants run does - its script runs on Phlox
        // either way - so its files are the same under --yengine as without.
        public override string Record(string revision, bool yengine) => RunPermrestore(revision, yengine);

        public override IEnumerable<(string Name, string Text)> Inputs =>
            new[]
            {
                ("permrestore.lsl", PermrestoreScript),
                ("permrestore.xml", PermrestoreDocument(PermrestoreItem, PermrestoreAsset, PermrestoreGranter, TakeControlsMask)),
                ("permrestore-empty.xml", PermrestoreDocument(PermrestoreEmptyItem, PermrestoreEmptyAsset, PermrestoreGranter, 0)),
                ("permrestore-zerogranter.xml", PermrestoreDocument(PermrestoreZeroItem, PermrestoreZeroAsset, ZeroGranter, TakeControlsMask)),
            };
    }

    // ── Restored permissions (P4.19l) ─────────────────────────────────────────

    // The three runs' items and assets, pinned so the documents and the recording
    // reproduce, and the granter key the documents carry as data. No other set of
    // this tool may pin one of them: the tool's rule is that the harness's
    // services are shared by every run of one process, and Variables.cs records
    // the strings and kill incident the rule was written for. (The pin's harness
    // now gives every harness its own asset service, its own bytecode folder and
    // its own YEngine state folder - so Q342's base64 set can pin variables'
    // …7777 and …8888 without either run reading the other's text. The rule is
    // kept anyway, none of this set's ids repeats any other set's, and
    // docs/found/Q268.md records what the sharing turned out to be.) The
    // granter key below is data the documents carry and nothing in the harness
    // reads as an id, so it need only be a key no set pins either.
    private static readonly UUID PermrestoreItem = new("00000000-0000-0000-0000-000000001313");
    private static readonly UUID PermrestoreAsset = new("00000000-0000-0000-0000-000000001414");
    private static readonly UUID PermrestoreEmptyItem = new("00000000-0000-0000-0000-000000001515");
    private static readonly UUID PermrestoreEmptyAsset = new("00000000-0000-0000-0000-000000001616");
    private static readonly UUID PermrestoreZeroItem = new("00000000-0000-0000-0000-000000001717");
    private static readonly UUID PermrestoreZeroAsset = new("00000000-0000-0000-0000-000000001818");
    private const string PermrestoreGranter = "00000000-0000-0000-0000-000000001919";
    private const string ZeroGranter = "00000000-0000-0000-0000-000000000000";

    // The mask the grant sections ask for: PERMISSION_TAKE_CONTROLS (SlConst),
    // the bit the denied call in the script asks for and the one P4.19h
    // recorded granted.
    private const int TakeControlsMask = global::Phlox.ScriptEngine.SlConst.PERMISSION_TAKE_CONTROLS;

    // The pin's refusal text: ShoutError's "Script error: " prefix (LSLSystemAPI.cs
    // 658-662) over the llTakeControls message (3420-3428). permissions.txt holds
    // the same line, and the Rust match checks the two files carry it byte for byte.
    private const string DenialText = "Script error: llTakeControls: PERMISSION_TAKE_CONTROLS not granted.";

    // The lines each run must speak before the tool reads it: two from the
    // restored script's region-start changed event, four from the fresh run's
    // state_entry, denial and arrival changed.
    private const int ReportedPermLines = 2;
    private const int ReportedDenialLines = 4;

    /// <summary>
    /// P4.19l's script, run by all four sections. <c>changed</c> is the event a
    /// restored running script gets at a region start (XMRInstCtor.cs 394-421
    /// posts it for StateSource.RegionStart) and the event a fresh rez gets
    /// after its <c>state_entry</c> (PhloxExecutionScheduler.cs 536-585,
    /// 619-634), so it reports what the engine holds: the mask and the granter
    /// key, read with the two getters both engines implement from the item's
    /// PermsMask and PermsGranter (YEngine LSL_Api.cs 4880-4895, Phlox
    /// LSLSystemAPI.cs 3406-3418). The <c>state_entry</c> is the fresh run's:
    /// it says the empty mask, then calls <c>llTakeControls</c> - the call P4.12
    /// defined and P4.19h recorded the denial of - and its marker must not be
    /// there in a restored run, which is why the three document sections assert
    /// "state-entry none". <c>CONTROL_LBUTTON</c> and <c>TRUE</c> are the pin's
    /// own constants (ScriptBaseClass, which both compilers reach).
    /// </summary>
    private const string PermrestoreScript =
        "default\n"
        + "{\n"
        + "    state_entry()\n"
        + "    {\n"
        + "        llSay(0, \"entry mask \" + (string)llGetPermissions());\n"
        + "        llTakeControls(CONTROL_LBUTTON, TRUE, FALSE);\n"
        + "    }\n"
        + "    changed(integer n)\n"
        + "    {\n"
        + "        llSay(0, \"changed mask \" + (string)llGetPermissions());\n"
        + "        llSay(0, \"changed key \" + (string)llGetPermissionsKey());\n"
        + "    }\n"
        + "}\n";

    /// <summary>
    /// The document the reader takes: the outer element says <c>Engine="XEngine"</c>,
    /// or YEngine's <c>SetXMLState</c> never sees it (XMREngine.cs 1176-1229); the
    /// inner <c>ScriptState</c> carries no <c>Engine</c> attribute and a
    /// <c>Variables</c> child - empty here, but the child whose presence sends
    /// <c>LoadScriptState</c> to <c>processXstate</c> (XMRInstCtor.cs 617-626).
    /// The <c>Permissions</c> element carries both attributes in the pin's own
    /// writer's order (XMRInstCapture.cs 127-136): a missing one is not a refusal
    /// of the element but a failure of the whole document (1089).
    /// </summary>
    private static string PermrestoreDocument(UUID item, UUID asset, string granter, int mask)
    {
        var sb = new StringBuilder();
        sb.Append("<State Engine=\"XEngine\" UUID=\"").Append(item).Append("\" Asset=\"").Append(asset).Append("\">\n");
        sb.Append("<ScriptState>\n");
        sb.Append("<State>default</State>\n");
        sb.Append("<Running>true</Running>\n");
        sb.Append("<Variables>\n");
        sb.Append("</Variables>\n");
        sb.Append("<Permissions granter=\"").Append(granter).Append("\" mask=\"")
            .Append(mask.ToString(CultureInfo.InvariantCulture)).Append("\"/>\n");
        sb.Append("</ScriptState>\n");
        sb.Append("</State>\n");
        return sb.ToString();
    }

    /// <summary>
    /// P4.19l's recording: the three carried-document sections, then the fresh
    /// Phlox denial section. The engine name the header carries is not written
    /// here: the first section takes it from <see cref="CarriedPermrestore"/>,
    /// which asks the scene's own script modules which of them holds the item.
    /// </summary>
    private static string RunPermrestore(string revision, bool yengine)
    {
        Section[] sections =
        {
            RunCarriedPermrestore("grant", PermrestoreItem, PermrestoreAsset, PermrestoreGranter, TakeControlsMask),
            RunCarriedPermrestore("empty", PermrestoreEmptyItem, PermrestoreEmptyAsset, PermrestoreGranter, 0),
            RunCarriedPermrestore("zerogranter", PermrestoreZeroItem, PermrestoreZeroAsset, ZeroGranter, TakeControlsMask),
            RunPermrestoreDenial(yengine),
        };

        var sb = new StringBuilder();
        Line(sb, "pin " + revision);
        Line(sb, "engine " + sections[0].Engine);
        Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(PermrestoreScript))));
        foreach (Section section in sections) sb.Append(section.Body);
        return sb.ToString();
    }

    /// <summary>
    /// One carried-document section. The document is carried state, so the region
    /// places the script on the engine that has it: Phlox is the shipped default
    /// and holds no row for the item, and YEngine holds the <c>.state</c> file
    /// <c>SetXMLState</c> wrote (SceneObjectPartInventory.cs 553-556,
    /// Scene.Inventory.cs 176-190). Nothing here asks for YEngine by name, so the
    /// recording carries both ends of that, and the item's restored granter and
    /// mask are read from the instance the region built, beside the two lines the
    /// running script itself reads back.
    /// </summary>
    private static Section RunCarriedPermrestore(string section, UUID item, UUID asset, string granter, int mask)
    {
        using var h = PermrestoreHarness();
        string document = PermrestoreDocument(item, asset, granter, mask);
        StartCarriedPermrestore(h, item, asset, document);

        // The region-start changed event of a running script: the mask and the key.
        if (!h.PumpUntil(() => ScriptLines(h).Length >= ReportedPermLines, Cap))
            throw new InvalidOperationException(
                "the restored script never reported: " + string.Join(" | ", h.Said));
        h.PumpFor(TimeSpan.FromMilliseconds(500));

        (string engine, bool running) = CarriedPermrestore(h, item);
        RequirePerm(running, "the document's Running flag did not start the script");
        XMRInst instance = h.YEngine.GetInstance(item);
        if (instance is null)
            throw new InvalidOperationException("YEngine holds no instance for the item");
        UUID heldGranter = instance.m_Item.PermsGranter;
        int heldMask = instance.m_Item.PermsMask;

        // The pin's rule applied to what the document asked: the grant survives
        // only when the mask is not zero and the granter is not the zero key, and
        // then both survive together; otherwise the item keeps the zero key and 0
        // the reader started with (XMRInstCtor.cs 814-815, 1058-1080, 1107-1110).
        bool askedSurvives = mask != 0 && !UUID.Parse(granter).IsZero();
        UUID wantGranter = askedSurvives ? UUID.Parse(granter) : UUID.Zero;
        int wantMask = askedSurvives ? mask : 0;
        RequirePerm(heldGranter == wantGranter && heldMask == wantMask,
            "the item holds granter " + heldGranter + " mask " + heldMask
            + ", and the document asked granter " + granter + " mask " + mask);

        // What the running script itself sees, which is the value a round trip
        // must not change (Q8): the two reads are what the engine holds, and
        // the state_entry marker is not there - the script was restored, not
        // started.
        string[] said = ScriptLines(h);
        RequirePerm(said.Length == ReportedPermLines,
            "the restored script said " + said.Length + " lines, not two");
        RequirePerm(said[0] == "changed mask " + heldMask.ToString(CultureInfo.InvariantCulture),
            "the restored mask the script reads is " + said[0]);
        RequirePerm(said[1] == "changed key " + heldGranter.ToString(),
            "the restored key the script reads is " + said[1]);
        RequirePerm(said.All(line => !line.StartsWith("entry", StringComparison.Ordinal)),
            "a fresh state_entry ran: " + string.Join(" | ", h.Said));
        foreach ((int channel, string message) in h.SaidOn)
            RequirePerm(channel == 0, "the restored script said on channel " + channel);

        var sb = new StringBuilder();
        Line(sb, "section " + section);
        Line(sb, "item " + item);
        Line(sb, "asset " + asset);
        Line(sb, "requested " + PhloxEngineName);
        Line(sb, "held " + engine);
        Line(sb, "document " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(document))));
        Line(sb, "perms-granter " + heldGranter.ToString());
        Line(sb, "perms-mask " + heldMask.ToString(CultureInfo.InvariantCulture));
        foreach (string line in said) Line(sb, "said " + line);
        Line(sb, "state-entry none");
        return new Section(engine, sb.ToString());
    }

    /// <summary>
    /// The denial P4.19h recorded, on the engine that speaks it. The same script,
    /// rezzed fresh into the harness prim: the region start's state source posts
    /// <c>state_entry</c> and then the arrival changed
    /// (PhloxExecutionScheduler.cs 536-585, 619-634), so the fresh run says the
    /// empty mask, is denied the take with the pin's text on DEBUG_CHANNEL
    /// (ShoutError, LSLSystemAPI.cs 658-662), and reads the empty mask and the
    /// zero key in the changed event after it. YEngine would say none of the
    /// denial - its <c>llTakeControls</c> is silent on an empty mask
    /// (LSL_Api.cs 4117-4139) - which is why this section runs on Phlox, the
    /// oracle engine (D124) and the flow Ferroan's session follows (P4.12).
    /// </summary>
    private static Section RunPermrestoreDenial(bool yengine)
    {
        using var h = new SchedulerHarness(withYEngine: yengine);
        RequireEngines(h, yengine);

        UUID item = h.RezScript(PermrestoreScript);
        if (!h.PumpUntil(
                () => h.SaidOn.Count >= ReportedDenialLines && h.RunStateOf(item) == "Waiting", Cap))
            throw new InvalidOperationException(
                "the denial script did not finish: " + string.Join(" | ", h.Said));
        h.PumpFor(TimeSpan.FromMilliseconds(500));
        RequirePerm(h.RunStateOf(item) == "Waiting", "the denial script is " + h.RunStateOf(item));

        var said = h.SaidOn.ToArray();
        RequirePerm(said.Length == ReportedDenialLines,
            "the denial script said " + said.Length + " lines, not four");
        RequirePerm(said[0].Channel == 0 && said[0].Message == "entry mask 0",
            "the denial script's first line is " + said[0].Message + " on channel " + said[0].Channel);
        RequirePerm(said[1].Channel == DebugChannel && said[1].Message == DenialText,
            "the denial is not the pin's text: channel " + said[1].Channel + " says " + said[1].Message);
        RequirePerm(said[2].Channel == 0 && said[2].Message == "changed mask 0",
            "the changed mask is " + said[2].Message);
        RequirePerm(said[3].Channel == 0 && said[3].Message == "changed key " + ZeroGranter,
            "the changed key is " + said[3].Message);

        var sb = new StringBuilder();
        Line(sb, "section denial");
        Line(sb, "engine " + h.Engine.Name);
        foreach ((int channel, string message) in said)
            Line(sb, "said " + channel + " " + Hex(Encoding.UTF8.GetBytes(message)));
        return new Section(h.Engine.Name, sb.ToString());
    }

    /// <summary>
    /// Write the document as this engine's carried state, add the item, and let the
    /// region place and start the script. <c>SetXMLState</c> writes the
    /// <c>.state</c> file the region's saved-state lookup then finds, so it goes
    /// first.
    /// </summary>
    private static void StartCarriedPermrestore(SchedulerHarness h, UUID item, UUID asset, string document)
    {
        if (!h.YEngine.SetXMLState(item, document))
            throw new InvalidOperationException("YEngine.SetXMLState refused the <Variables> document");
        TaskInventoryHelpers.AddScript(
            h.Scene.AssetService, h.Prim, item, asset, "permrestore", PermrestoreScript);
        int started = h.Prim.ParentGroup.CreateScriptInstances(0, false, PhloxEngineName, 0);
        RequirePerm(started == 1, "the region started " + started + " scripts, not one");
        h.Prim.ParentGroup.ResumeScripts();
    }

    /// <summary>
    /// Which script engine the region placed the item on, and whether it is
    /// running: every script module registered on the scene, each asked whether it
    /// holds the item. That is the region's own walk (SceneBase.cs 505, and the
    /// saved-state lookup in Scene.Inventory.cs 176-190 that
    /// <c>CreateScriptInstance</c> reaches through SceneObjectPartInventory.cs
    /// 553-556), so the name that comes back is the engine the region chose for a
    /// script it was asked to put on <see cref="PhloxEngineName"/>. Exactly one
    /// module may hold the item, and it has to be the engine whose
    /// <c>GetInstance</c> the caller then reads: the granter and the mask in the
    /// recording are <c>processXstate</c>'s, and an engine that is not YEngine
    /// would make them mean nothing.
    /// </summary>
    private static (string Engine, bool Running) CarriedPermrestore(SchedulerHarness h, UUID item)
    {
        string? held = null;
        bool running = false;
        foreach (IScriptModule module in h.Scene.RequestModuleInterfaces<IScriptModule>())
        {
            if (!module.HasScript(item, out bool moduleRunning)) continue;
            RequirePerm(held is null, "both " + held + " and " + module.ScriptEngineName
                + " hold the item, so the region did not choose an engine for it");
            held = module.ScriptEngineName;
            running = moduleRunning;
        }
        RequirePerm(held is not null, "no script engine on the scene holds the item");
        RequirePerm(held == h.YEngine.ScriptEngineName, "the region placed the script on " + held
            + ", not on " + h.YEngine.ScriptEngineName + ", whose reader is the one this run reads");
        return (held!, running);
    }

    private static SchedulerHarness PermrestoreHarness()
    {
        var h = new SchedulerHarness(withYEngine: true);
        if (h.YEngine is null)
            throw new InvalidOperationException("the restored-permissions run needs YEngine on the scene");
        return h;
    }

    private static void RequirePerm(bool ok, string problem)
    {
        if (!ok) throw new InvalidOperationException("script oracle permrestore run: " + problem);
    }
}