// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// link.txt: P4.19e's link message — a two-prim linkset whose sender, in the
// root prim (link 1), messages the child prim (link 2) with llMessageLinked
// when touched. The recording carries which scripts of the targeted prim the
// engine posted the message to and what each made of it — the target's
// handler ran on the message's params with the empty detect array the call
// builds, the plain script's post was dropped for want of a handler — the
// params and the detect array both posts carry (a post that carried no
// detect array at all would read `null`, never the empty array), the five
// lines the scripts said, and the untargeted root prim's sender, handler and
// all, hearing nothing inside the window the run holds open. The three
// scripts are link-sender.lsl, link-target.lsl and link-plain.lsl; the three
// taps are pumped as a group (EventTap.PumpGroupUntil/PumpGroupFor), every
// pass waiting for the engine's object posts to reach the scheduler
// (Program.LanesDrained) before it runs them, so no event runs unwrapped.

namespace Ferroan.ScriptOracle;

internal static partial class Program
{
    private sealed class LinkSet : RecordingSet
    {
        public override string Name => "link";

        public override string Record(string revision, bool yengine) => RunLink(revision, yengine);

        public override IEnumerable<(string Name, string Text)> Inputs =>
            new[]
            {
                ("link-sender.lsl", SenderScript),
                ("link-target.lsl", TargetScript),
                ("link-plain.lsl", PlainScript),
            };
    }

    // The link-message run's linkset (P4.19e): the root at link 1 and the child
    // at link 2, the numbers the region's own link path gives them.
    private static readonly UUID RootId = new("00000000-0000-0000-0000-000000006666");
    private static readonly UUID ChildId = new("00000000-0000-0000-0000-000000007777");
    private static readonly Vector3 RootAt = new(12.5f, 40f, 23f);
    private static readonly Vector3 ChildAt = new(14.5f, 40f, 23f);

    // P4.19e's three scripts. The sender lives in the root prim of the two-prim
    // linkset and messages the child prim (link 2) when touched; it carries a
    // link_message handler of its own, so the recording's silence from it is a
    // fact about targeting, not about handlers. The target and the plain script
    // live in the child, the targeted prim: the target's handler says what the
    // event carried, and the plain script has no handler, so the post the engine
    // makes to it is dropped for want of one.
    private const string SenderScript =
        "// P4.19e's sender: in the root prim, it messages the child prim (link 2).\n"
        + "default\n{\n"
        + "    state_entry()\n    {\n        llSay(0, \"sender entry\");\n    }\n"
        + "    touch_start(integer num_detected)\n    {\n"
        + "        llMessageLinked(2, 42, \"hello\", \"42424242-4242-4242-4242-424242424242\");\n"
        + "        llSay(0, \"sender sent\");\n    }\n"
        + "    link_message(integer sender_num, integer num, string str, key id)\n    {\n"
        + "        llSay(0, \"sender got \" + (string)sender_num + \" \" + (string)num + \" \" + str + \" \" + (string)id);\n    }\n"
        + "}\n";

    private const string TargetScript =
        "// P4.19e's target: in the child prim, the prim the sender messages.\n"
        + "default\n{\n"
        + "    state_entry()\n    {\n        llSay(0, \"target entry\");\n    }\n"
        + "    link_message(integer sender_num, integer num, string str, key id)\n    {\n"
        + "        llSay(0, \"target got \" + (string)sender_num + \" \" + (string)num + \" \" + str + \" \" + (string)id);\n    }\n"
        + "}\n";

    private const string PlainScript =
        "// P4.19e's plain script: in the same child prim, with no link_message handler.\n"
        + "default\n{\n"
        + "    state_entry()\n    {\n        llSay(0, \"plain entry\");\n    }\n"
        + "}\n";

    // ── The link message ─────────────────────────────────────────────────────

    // P4.19e: a two-prim linkset on Phlox. The sender in the root prim (link 1)
    // is touched through the scene's own grab path and messages the child prim
    // (link 2) with llMessageLinked (LSLSystemAPI.cs 3076-3089): the engine
    // posts the event to every script of the targeted prim on its pool lane
    // (PostObjectEvent and DrainPrimLane, PhloxEngine.cs 1968-2057), with the
    // sender's link number, num, str and id as its params and the empty detect
    // array the call builds (new DetectParams[0]). The scheduler runs the
    // target's handler and drops the plain script's post for want of a handler
    // (PhloxExecutionScheduler.FindEventHandler, ProcessEventQueue). The root is
    // not the target: its sender carries a handler of its own and hears nothing.
    // The 50 ms back-pressure (LSLSystemAPI.cs 305-323) is P4.19o's recording:
    // both receivers' queues are empty here, so the call does not sleep.
    private static string RunLink(string revision, bool yengine)
    {
        using var h = new SchedulerHarness(withYEngine: yengine);
        RequireEngines(h, yengine);

        var root = new SceneObjectPart(Owner, PrimitiveBaseShape.Default, Vector3.Zero, Quaternion.Identity, Vector3.Zero)
        {
            Name = "Root",
            UUID = RootId,
            Scale = Vector3.One,
        };
        var rootGroup = new SceneObjectGroup(root);
        h.Scene.AddNewSceneObject(rootGroup, false);
        rootGroup.AbsolutePosition = RootAt;

        var child = new SceneObjectPart(Owner, PrimitiveBaseShape.Default, Vector3.Zero, Quaternion.Identity, Vector3.Zero)
        {
            Name = "Child",
            UUID = ChildId,
            Scale = Vector3.One,
        };
        var childGroup = new SceneObjectGroup(child);
        h.Scene.AddNewSceneObject(childGroup, false);
        childGroup.AbsolutePosition = ChildAt;

        // The link, as the region makes it when the two prims are linked: the
        // child's group leaves the scene and its part joins the root's, the root
        // taking link 1 and the child link 2 (SceneObjectGroup.LinkPartsToGroup).
        rootGroup.LinkToGroup(childGroup);
        if (rootGroup.PrimCount != 2 || rootGroup.RootPart != root
            || child.ParentGroup != rootGroup || root.LinkNum != 1 || child.LinkNum != 2)
            throw new InvalidOperationException(
                "the linkset is not two prims at links 1 and 2: " + rootGroup.PrimCount
                + " prims, root link " + root.LinkNum + ", child link " + child.LinkNum);

        // The three scripts, one at a time so their entries run in a fixed order:
        // the sender in the root; the target and the plain script in the child.
        var taps = new List<EventTap>();
        UUID senderItem = h.RezScriptInto(root, SenderScript);
        var senderTap = new EventTap(h, senderItem);
        taps.Add(senderTap);
        if (!senderTap.PumpGroupUntil(taps,
                () => senderTap.Finished(SupportedEventList.Events.STATE_ENTRY) && h.RunStateOf(senderItem) == "Waiting",
                Cap))
            throw new InvalidOperationException("the sender did not finish state_entry: " + h.RunStateOf(senderItem));
        UUID targetItem = h.RezScriptInto(child, TargetScript);
        var targetTap = new EventTap(h, targetItem);
        taps.Add(targetTap);
        if (!targetTap.PumpGroupUntil(taps,
                () => targetTap.Finished(SupportedEventList.Events.STATE_ENTRY) && h.RunStateOf(targetItem) == "Waiting",
                Cap))
            throw new InvalidOperationException("the target did not finish state_entry: " + h.RunStateOf(targetItem));
        UUID plainItem = h.RezScriptInto(child, PlainScript);
        var plainTap = new EventTap(h, plainItem);
        taps.Add(plainTap);
        if (!plainTap.PumpGroupUntil(taps,
                () => plainTap.Finished(SupportedEventList.Events.STATE_ENTRY) && h.RunStateOf(plainItem) == "Waiting",
                Cap))
            throw new InvalidOperationException("the plain script did not finish state_entry: " + h.RunStateOf(plainItem));

        // The touch, through the scene's own grab path: EventManager.TriggerObjectGrab
        // into the engine's OnObjectGrab (PhloxEngine.cs 1115-1127). The touch and
        // the message it raises both go on the pool lane; every group pass waits for
        // the lane to empty before its execution pass, so each tap wraps an event
        // before the scheduler runs it (EventTap.GroupPassOnce).
        h.Scene.EventManager.TriggerObjectGrab(
            root.LocalId, root.LocalId, Vector3.Zero, NullClient.Create(), new SurfaceTouchEventArgs());
        if (!senderTap.PumpGroupUntil(taps,
                () => senderTap.Finished(SupportedEventList.Events.TOUCH_START)
                    && targetTap.Finished(SupportedEventList.Events.LINK_MESSAGE)
                    && plainTap.Finished(SupportedEventList.Events.LINK_MESSAGE),
                Cap))
            throw new InvalidOperationException(
                "the link message did not run its course: sender " + h.RunStateOf(senderItem)
                + ", target " + h.RunStateOf(targetItem) + ", plain " + h.RunStateOf(plainItem));

        // A fixed window after it, so an event that comes later is recorded too:
        // the untargeted prim's silence is a silence held inside a window, not one
        // taken before a late delivery could land.
        senderTap.PumpGroupFor(taps, TimeSpan.FromMilliseconds(500));
        if (h.RunStateOf(senderItem) != "Waiting" || h.RunStateOf(targetItem) != "Waiting"
            || h.RunStateOf(plainItem) != "Waiting")
            throw new InvalidOperationException(
                "a script is not Waiting after the window: sender " + h.RunStateOf(senderItem)
                + ", target " + h.RunStateOf(targetItem) + ", plain " + h.RunStateOf(plainItem));

        var sb = new StringBuilder();
        Line(sb, "pin " + revision);
        Line(sb, "engine " + h.Engine.Name);
        Line(sb, "script sender " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(SenderScript))));
        Line(sb, "script target " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(TargetScript))));
        Line(sb, "script plain " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(PlainScript))));
        Line(sb, "prim root " + RootId + " owner " + Owner + " at " + V(RootAt) + " link " + root.LinkNum);
        Line(sb, "prim child " + ChildId + " owner " + Owner + " at " + V(ChildAt) + " link " + child.LinkNum);
        foreach (var (tag, tap) in new[] { ("sender", senderTap), ("target", targetTap), ("plain", plainTap) })
            foreach (string e in tap.Log)
                Line(sb, "event " + tag + " " + e);
        foreach (var (tag, tap) in new[] { ("target", targetTap), ("plain", plainTap) })
            foreach (PostedEvent evt in tap.Seen())
            {
                if (evt.EventType != SupportedEventList.Events.LINK_MESSAGE) continue;
                // The row names the empty detect array as one of its observations, so the
                // recording tells an empty array from none at all: the engine's own post
                // path always carries one (llMessageLinked builds new DetectParams[0],
                // LSLSystemAPI.cs 3076-3089, and ConvertDetectParams, PhloxEngine.cs
                // 2477-2479, turns even a null into Array.Empty), so a null here would
                // mean the post did not come through that path. Record which of the two
                // it is; never write none as the empty array.
                string detect = evt.DetectVars == null
                    ? "null"
                    : evt.DetectVars.Length.ToString(CultureInfo.InvariantCulture);
                Line(sb, "detect " + tag + " " + evt.EventType + " " + detect);
                object[] args = evt.Args ?? Array.Empty<object>();
                if (args.Length != 4)
                    throw new InvalidOperationException("the link_message event carries " + args.Length + " params");
                Line(sb, "args " + tag + " " + evt.EventType + " " + (int)args[0] + " " + (int)args[1] + " "
                     + Hex(Encoding.UTF8.GetBytes((string)args[2])) + " " + (string)args[3]);
            }
        foreach (var (channel, message) in h.SaidOn)
            Line(sb, "said " + channel + " " + Hex(Encoding.UTF8.GetBytes(message)));
        Line(sb, "queue sender " + senderTap.Queue().Count);
        Line(sb, "queue target " + targetTap.Queue().Count);
        Line(sb, "queue plain " + plainTap.Queue().Count);
        return sb.ToString();
    }
}
