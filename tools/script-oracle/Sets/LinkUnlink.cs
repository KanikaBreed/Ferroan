// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// link-unlink.txt: Q507's recording (P4.G12.10, "Link and unlink") —
// llCreateLink, llBreakLink and llBreakAllLinks against the pin
// (LSLSystemAPI.cs 6797-6999 at Pin10 7dbaf74dd6), eleven sections:
//
// - create-link: the caller's script links a solo child into its own group
//   (`parent != 0`), with PERMISSION_CHANGE_LINKS granted by the owner. The
//   recording carries the merged structure — the child at link 2 under the
//   caller's root — every script's changed masks and says, and the run's
//   settled state. The absorbed part's script is fired on by the merged
//   group's own event, so the aux section proves the event reaches the
//   absorbed prim's scripts and not the caller's alone.
// - create-link-parent-zero: the same link with `parent == 0`, which picks
//   the target's group as the survivor: the structure carries the caller's
//   part under the child's root instead.
// - create-link-no-permission: the fresh item — the mask gate shouts and the
//   script sleeps the call's own second; nothing links and nothing fires.
// - create-link-granter-foreign: the mask granted by another agent — the
//   granter gate shouts YEngine's text with no sleep; nothing links.
// - create-link-foreign-owner: the target owned by another agent — the core's
//   owner-and-modify gate shouts and nothing links.
// - break-child: a two-prim linkset breaks link 2. The delinked part takes
//   the event from `DelinkFromGroup`'s `sendEvents` and the broken group
//   takes its own on the root that remains — one mask each, in that order.
// - break-root: a three-prim linkset breaks the root. Every child delinks in
//   link order (one mask each), the broken group fires on the root that
//   remains, and the two children re-link under the first — which fires on
//   them all again. The structure carries the re-linked pair and the old
//   root's solo; the aux scripts' two masks each are the re-link's proof.
// - break-link-no-permission: the fresh item on a two-prim set — the shout,
//   the sleep, nothing broken.
// - break-all: the three-prim set breaks every child. The pin fires once per
//   child — the leaving part, then the group's still-held parts — so the
//   caller's root takes two masks and the late-leaving child takes two, and
//   the structure is three solos.
// - break-all-no-permission: the fresh item — the shout carries only the
//   chat throttle's pause (no `ScriptSleep` on this path) and nothing breaks.
// - break-all-granter-foreign: the granter gate — the shout, no sleep,
//   nothing breaks.
//
// Every script of a section carries a `changed()` handler that says its
// identity and the mask it was handed, and an identity is baked into its
// source, so the recording attributes every channel-0 say to its script and
// compares the streams per script — the order one script's lines arrive in
// is the scheduler's, and the recording does not rest a byte on it. The
// arrival change the rez brings (CHANGED_REGION_START, 1024, posted because
// every state here carries `changed()`) is the first mask of every script's
// stream, exactly as the changed recording's is.
//
// Beside the says, every script's tap carries the changed masks posted to
// it — read from the posted event's own argument, in post order — and the
// recording writes them per script: the fire sequence the pin ran,
// independent of the handler output. The run asserts the two agree.
//
// The structure lines read the parts after the run: each part's own UUID,
// its `LinkNum` and its group's root UUID, in the section's fixed part
// order. The Rust compare in
// crates/ferroan-scene/src/frame/tests/link_unlink_replay.rs replays every
// section on the Ferroan frame through the region-start path, under the
// no-module edit mode the harness's module-less scene answers in, and reads
// the structure back through the frame.
//
// The harness scene registers no permissions module, so the pin's
// `CanEditObject` (Scene.Permissions.cs 462-474) answers true everywhere and
// the sections' permission evidence is the item's own grant — which is what
// the gates read (LSLSystemAPI.cs 6802-6819, 6886-6894, 6965-6980). The
// `[YEngine] AutomaticLinkPermission` config defaults false (PhloxEngine.cs
// 299), so the pin runs the gates as written; docs/found/Q507.md records
// Ferroan's counterpart.

namespace Ferroan.ScriptOracle;

internal static partial class Program
{
    private sealed class LinkUnlinkSet : RecordingSet
    {
        public override string Name => "link-unlink";

        public override string Record(string revision, bool yengine) => RunLinkUnlink(revision, yengine);

        public override IEnumerable<(string Name, string Text)> Inputs =>
            new[]
            {
                ("link-unlink-caller-create.lsl", CallerCreate),
                ("link-unlink-caller-create-zero.lsl", CallerCreateZero),
                ("link-unlink-caller-create-foreign.lsl", CallerCreateForeign),
                ("link-unlink-caller-break-child.lsl", CallerBreakChild),
                ("link-unlink-caller-break-root.lsl", CallerBreakRoot),
                ("link-unlink-caller-break-all.lsl", CallerBreakAll),
                ("link-unlink-aux.lsl", AuxScript("AUX")),
                ("link-unlink-aux2.lsl", AuxScript("AUX2")),
            };
    }

    // The recording's fixed ids, none of them used by another set (the rule
    // for ids a recording names): the caller's part, the child, the second
    // child, the foreign-owned target, and the foreign agent that owns it
    // and grants on the foreign-granter sections.
    private static readonly UUID Q507Source = new("00000000-0000-0000-0000-000050700001");
    private static readonly UUID Q507Child = new("00000000-0000-0000-0000-000050700002");
    private static readonly UUID Q507Second = new("00000000-0000-0000-0000-000050700003");
    private static readonly UUID Q507Foreign = new("00000000-0000-0000-0000-000050700004");
    private static readonly UUID Q507Other = new("00000000-0000-0000-0000-000050700005");

    // The second child's place, between the first child's and the far corner.
    private static readonly Vector3 Q507SecondAt = new(12.5f, 60f, 23f);

    /// <summary>The section's shape: the parts, the scripts on them, and
    /// whether the child parts start linked to the caller's.</summary>
    private enum LinkLayout
    {
        /// <summary>The caller's solo and a solo child — the create sections.</summary>
        TwoSolo,
        /// <summary>The caller's solo and a solo foreign-owned part — the foreign-owner section.</summary>
        ForeignSolo,
        /// <summary>A two-prim linkset: the caller's root and an aux child.</summary>
        LinkedTwo,
        /// <summary>A three-prim linkset: the caller's root and two aux children.</summary>
        LinkedThree,
    }

    /// <summary>One section: its name, its layout, the caller's source, the
    /// grant written on the caller's item (null grants nothing — the fresh
    /// item), the call the recording names, and the changed masks every
    /// script must be posted: the arrival's 1024 first, then the operation's
    /// own. A merge carries a 32768 (POSITION) per absorbed part — the
    /// `OffsetPosition` setter the merge's repositioning rides fires it on
    /// every absorbed part, the absorbed root at `SceneObjectGroup.cs` 4392
    /// and each non-root through `LinkNonRootPart` at 4842
    /// (`SceneObjectPart.cs` 969 fires it on every assignment) — so a create
    /// posts it on the absorbed side and the root break's re-link on the child
    /// it absorbs; a delink repositions through the plain setters and posts
    /// none. The expected says derive from these — each script's base line
    /// (the caller's `done`, the aux scripts' `ready`) plus one per mask —
    /// and so does the channel-0 total.</summary>
    private sealed record LinkSection(
        string Name,
        LinkLayout Layout,
        string Caller,
        UUID? Granter,
        int Mask,
        string Call,
        int[] CallerFires,
        int[] AuxFires,
        int[] Aux2Fires,
        int Errors);

    private static LinkSection[] LinkSections =>
        new[]
        {
            new LinkSection(
                "create-link",
                LinkLayout.TwoSolo,
                CallerCreate,
                Owner,
                SlConst.PERMISSION_CHANGE_LINKS,
                "llCreateLink(\"" + Q507Child + "\", 1)",
                new[] { 1024, 32 },
                new[] { 1024, 32768, 32 },
                new int[0],
                0),
            new LinkSection(
                "create-link-parent-zero",
                LinkLayout.TwoSolo,
                CallerCreateZero,
                Owner,
                SlConst.PERMISSION_CHANGE_LINKS,
                "llCreateLink(\"" + Q507Child + "\", 0)",
                new[] { 1024, 32768, 32 },
                new[] { 1024, 32 },
                new int[0],
                0),
            new LinkSection(
                "create-link-no-permission",
                LinkLayout.TwoSolo,
                CallerCreate,
                null,
                0,
                "llCreateLink(\"" + Q507Child + "\", 1)",
                new[] { 1024 },
                new[] { 1024 },
                new int[0],
                1),
            new LinkSection(
                "create-link-granter-foreign",
                LinkLayout.TwoSolo,
                CallerCreate,
                Q507Other,
                SlConst.PERMISSION_CHANGE_LINKS,
                "llCreateLink(\"" + Q507Child + "\", 1)",
                new[] { 1024 },
                new[] { 1024 },
                new int[0],
                1),
            new LinkSection(
                "create-link-foreign-owner",
                LinkLayout.ForeignSolo,
                CallerCreateForeign,
                Owner,
                SlConst.PERMISSION_CHANGE_LINKS,
                "llCreateLink(\"" + Q507Foreign + "\", 1)",
                new[] { 1024 },
                new int[0],
                new int[0],
                1),
            new LinkSection(
                "break-child",
                LinkLayout.LinkedTwo,
                CallerBreakChild,
                Owner,
                SlConst.PERMISSION_CHANGE_LINKS,
                "llBreakLink(2)",
                new[] { 1024, 32 },
                new[] { 1024, 32 },
                new int[0],
                0),
            new LinkSection(
                "break-root",
                LinkLayout.LinkedThree,
                CallerBreakRoot,
                Owner,
                SlConst.PERMISSION_CHANGE_LINKS,
                "llBreakLink(1)",
                new[] { 1024, 32 },
                new[] { 1024, 32, 32 },
                new[] { 1024, 32, 32768, 32 },
                0),
            new LinkSection(
                "break-link-no-permission",
                LinkLayout.LinkedTwo,
                CallerBreakChild,
                null,
                0,
                "llBreakLink(2)",
                new[] { 1024 },
                new[] { 1024 },
                new int[0],
                1),
            new LinkSection(
                "break-all",
                LinkLayout.LinkedThree,
                CallerBreakAll,
                Owner,
                SlConst.PERMISSION_CHANGE_LINKS,
                "llBreakAllLinks()",
                new[] { 1024, 32, 32 },
                new[] { 1024, 32 },
                new[] { 1024, 32, 32 },
                0),
            new LinkSection(
                "break-all-no-permission",
                LinkLayout.LinkedTwo,
                CallerBreakAll,
                null,
                0,
                "llBreakAllLinks()",
                new[] { 1024 },
                new[] { 1024 },
                new int[0],
                1),
            new LinkSection(
                "break-all-granter-foreign",
                LinkLayout.LinkedTwo,
                CallerBreakAll,
                Q507Other,
                SlConst.PERMISSION_CHANGE_LINKS,
                "llBreakAllLinks()",
                new[] { 1024 },
                new[] { 1024 },
                new int[0],
                1),
        };

    // The six caller sources: the create family (parent 1, parent 0, the
    // foreign target), the break family (the child, the root, all children).
    // The sections that differ only by their grant share one source. The
    // identity is baked in so the recording attributes every say, and the
    // operation is the section's own.
    private static string CallerCreate => CallerScript("llCreateLink(\"" + Q507Child + "\", 1);");
    private static string CallerCreateZero => CallerScript("llCreateLink(\"" + Q507Child + "\", 0);");
    private static string CallerCreateForeign => CallerScript("llCreateLink(\"" + Q507Foreign + "\", 1);");
    private static string CallerBreakChild => CallerScript("llBreakLink(2);");
    private static string CallerBreakRoot => CallerScript("llBreakLink(1);");
    private static string CallerBreakAll => CallerScript("llBreakAllLinks();");

    private static string CallerScript(string operation) =>
        "// Q507 (P4.G12.10): one link-unlink section's caller script — the\n"
        + "// operation and the delivery proof. The identity is baked in so the\n"
        + "// recording attributes every say to its script, and the arrival change\n"
        + "// the rez brings is one of the masks the handler names.\n"
        + "default\n{\n"
        + "    state_entry()\n"
        + "    {\n"
        + "        " + operation + "\n"
        + "        llSay(0, \"CALLER done\");\n"
        + "    }\n"
        + "    changed(integer c)\n"
        + "    {\n"
        + "        llSay(0, \"CALLER changed \" + (string)c);\n"
        + "    }\n"
        + "}\n";

    /// <summary>The aux script: one identity, the entry line, and the handler
    /// that names every mask it is handed. The aux scripts sit on the child
    /// parts, so their streams carry the operation's fires the caller's own
    /// script cannot see.</summary>
    private static string AuxScript(string identity) =>
        "// Q507 (P4.G12.10): one link-unlink section's aux script — the entry\n"
        + "// line and the delivery proof on a child part. The identity is baked in\n"
        + "// so the recording attributes every say to its script.\n"
        + "default\n{\n"
        + "    state_entry()\n"
        + "    {\n"
        + "        llSay(0, \"" + identity + " ready\");\n"
        + "    }\n"
        + "    changed(integer c)\n"
        + "    {\n"
        + "        llSay(0, \"" + identity + " changed \" + (string)c);\n"
        + "    }\n"
        + "}\n";

    /// <summary>
    /// The eleven sections, one harness each: the parts of the layout, the
    /// aux scripts settled before the caller rezes, the caller's operation,
    /// and the recording's lines — the setup, the grant, the call, every
    /// script's run state, queue, posted masks and attributed says, the
    /// section's shouts, and the structure the run left.
    /// </summary>
    private static string RunLinkUnlink(string revision, bool yengine)
    {
        var sb = new StringBuilder();
        Line(sb, "pin " + revision);

        foreach (var section in LinkSections)
        {
            using var h = LinkHarness(yengine);

            // The parts of the layout, in the recording's fixed order.
            var callerPart = NewPart(h, Q507Source, Owner, PrimAt);
            SceneObjectPart? auxPart = null;
            SceneObjectPart? aux2Part = null;
            SceneObjectPart? foreignPart = null;
            switch (section.Layout)
            {
                case LinkLayout.TwoSolo:
                    auxPart = NewPart(h, Q507Child, Owner, NearAt);
                    break;
                case LinkLayout.ForeignSolo:
                    foreignPart = NewPart(h, Q507Foreign, Q507Other, FarAt);
                    break;
                case LinkLayout.LinkedTwo:
                    auxPart = NewPart(h, Q507Child, Owner, NearAt);
                    LinkInto(callerPart, auxPart);
                    break;
                case LinkLayout.LinkedThree:
                    auxPart = NewPart(h, Q507Child, Owner, NearAt);
                    aux2Part = NewPart(h, Q507Second, Owner, Q507SecondAt);
                    LinkInto(callerPart, auxPart);
                    LinkInto(callerPart, aux2Part);
                    break;
            }

            // The aux scripts first, settled on their own: the caller's run
            // must not race their entry, and their arrival change must be
            // delivered before the operation posts over it.
            var auxItems = new List<(string Role, UUID Item, string Identity, EventTap Tap)>();
            if (auxPart != null)
            {
                auxItems.Add(AuxRez(h, auxPart, "aux", AuxScript("AUX")));
            }
            if (aux2Part != null)
            {
                auxItems.Add(AuxRez(h, aux2Part, "aux2", AuxScript("AUX2")));
            }
            if (auxItems.Count > 0)
            {
                var auxTaps = auxItems.Select(a => a.Tap).ToList();
                if (!auxTaps[0].PumpGroupUntil(
                        auxTaps,
                        () => auxItems.All(a =>
                            h.RunStateOf(a.Item) == "Waiting"
                            && h.SaidOn.Count(s => s.Channel == 0 && s.Message == a.Identity + " ready") == 1
                            && h.SaidOn.Count(s => s.Channel == 0
                                && s.Message == a.Identity + " changed 1024") == 1),
                        Cap))
                    throw new InvalidOperationException(
                        "the aux scripts did not settle: " + DiagnoseAux(h, auxItems));
                foreach (var a in auxItems)
                {
                    Require(
                        a.Tap.ChangedMasks.SequenceEqual(new[] { 1024 }),
                        $"the {a.Identity} script was posted {a.Tap.ChangedMasks.Count} changed events before the caller ran");
                }
            }
            var taps = auxItems.Select(a => a.Tap).ToList();

            // The caller's rez and its grant, written the way the pin's rig
            // writes it (ApiCallRig.Grant): the load is posted, not run
            // (PhloxEngine.cs 826-837), so the first pump sees the grant.
            UUID callerItem = h.RezScriptInto(callerPart, section.Caller);
            if (section.Granter.HasValue)
            {
                TaskInventoryItem? self = callerPart.Inventory.GetInventoryItem(callerItem);
                Require(self != null, "the rezzed item is not the caller part's");
                self!.PermsGranter = section.Granter.Value;
                self.PermsMask = section.Mask;
            }
            var callerTap = new EventTap(h, callerItem);
            taps.Add(callerTap);

            int wantSaid = 1 + section.CallerFires.Length;
            foreach (var a in auxItems)
            {
                wantSaid += 1 + (a.Identity == "AUX" ? section.AuxFires.Length : section.Aux2Fires.Length);
            }
            var allTaps = taps.ToList();
            if (!allTaps[0].PumpGroupUntil(
                    allTaps,
                    () => h.RunStateOf(callerItem) == "Waiting"
                        && auxItems.All(a => h.RunStateOf(a.Item) == "Waiting")
                        && h.SaidOn.Count(s => s.Channel == 0) >= wantSaid
                        && h.SaidOn.Count(s => s.Channel == DebugChannel) >= section.Errors,
                    Cap))
                throw new InvalidOperationException(
                    "the section did not settle: " + h.Diagnose(callerItem)
                    + " " + DiagnoseAux(h, auxItems));
            // A fixed window after it, so a line that comes later is recorded
            // too, and the strict checks below run on the settled run.
            allTaps[0].PumpFor(TimeSpan.FromMilliseconds(500));
            Require(h.RunStateOf(callerItem) == "Waiting",
                "the caller script is " + h.RunStateOf(callerItem));
            foreach (var a in auxItems)
            {
                Require(h.RunStateOf(a.Item) == "Waiting", $"the {a.Role} script is " + h.RunStateOf(a.Item));
            }

            // The fires and the says, asserted per script: the tap's posted
            // masks in order, and the attributed channel-0 lines — the base
            // line first, then one per posted mask, the handler's own text.
            Require(callerTap.ChangedMasks.SequenceEqual(section.CallerFires),
                $"the {section.Name} section's caller script was posted [{string.Join(",", callerTap.ChangedMasks)}], not [{string.Join(",", section.CallerFires)}]");
            foreach (var a in auxItems)
            {
                int[] want = a.Identity == "AUX" ? section.AuxFires : section.Aux2Fires;
                Require(a.Tap.ChangedMasks.SequenceEqual(want),
                    $"the {section.Name} section's {a.Role} script was posted [{string.Join(",", a.Tap.ChangedMasks)}], not [{string.Join(",", want)}]");
            }
            var ch0 = h.SaidOn.Where(s => s.Channel == 0).ToList();
            Require(ch0.Count == wantSaid,
                $"the section said {ch0.Count} channel-0 lines, not {wantSaid}");
            Require(
                h.SaidOn.Count == wantSaid + section.Errors,
                $"the section said or shouted {h.SaidOn.Count} lines, not {wantSaid + section.Errors}");
            var callerSaid = ExpectRole(ch0, "CALLER", wantSaidCaller(section));
            var auxSaid = auxItems
                .Select(a => (Item: a, Said: ExpectRole(ch0, a.Identity, wantSaidAux(section, a.Identity))))
                .ToList();

            // The section's lines: the setup, the grant, the call, the runs,
            // the shouts and the structure the run left.
            Line(sb, "section " + section.Name);
            Line(sb, "engine " + h.Engine.Name);
            Line(sb, "script caller " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(section.Caller))));
            if (auxPart != null)
            {
                Line(sb, "script aux " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(AuxScript("AUX")))));
            }
            if (aux2Part != null)
            {
                Line(sb, "script aux2 " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(AuxScript("AUX2")))));
            }
            Line(sb, "part " + Q507Source + " owner " + Owner);
            if (auxPart != null)
            {
                Line(sb, "part " + Q507Child + " owner " + Owner);
            }
            if (aux2Part != null)
            {
                Line(sb, "part " + Q507Second + " owner " + Owner);
            }
            if (foreignPart != null)
            {
                Line(sb, "part " + Q507Foreign + " owner " + Q507Other);
            }
            if (section.Granter.HasValue)
            {
                Line(sb, "grant " + section.Granter.Value + " " + section.Mask);
            }
            Line(sb, "call " + section.Call);
            WriteRole(sb, h, callerTap, callerItem, "caller", callerSaid);
            foreach (var (item, said) in auxSaid)
            {
                WriteRole(sb, h, item.Tap, item.Item, item.Role, said);
            }
            foreach (var (channel, message) in h.SaidOn)
            {
                if (channel == DebugChannel)
                {
                    Line(sb, "error " + Hex(Encoding.UTF8.GetBytes(message)));
                }
            }
            WriteStructure(sb, callerPart);
            if (auxPart != null)
            {
                WriteStructure(sb, auxPart);
            }
            if (aux2Part != null)
            {
                WriteStructure(sb, aux2Part);
            }
            if (foreignPart != null)
            {
                WriteStructure(sb, foreignPart);
            }
        }

        return sb.ToString();
    }

    /// <summary>A harness for the link sections: the chat throttle's config
    /// the said runs use and the ChatModule that records every llSay and
    /// every DEBUG_CHANNEL shout, as the changed and animation sections'
    /// are. No permissions module is set up, so the pin's CanEditObject
    /// answers true everywhere, as the harness scene it mirrors does.</summary>
    private static SchedulerHarness LinkHarness(bool yengine)
    {
        var h = new SchedulerHarness(cfg => cfg.AddConfig("Chat"), withYEngine: yengine);
        RequireEngines(h, yengine);
        SceneHelpers.SetupSceneModules(h.Scene, h.Config, new ChatModule());
        return h;
    }

    /// <summary>One part of the layout at the recording's uuid and owner,
    /// held in the scene as a solo group at its place.</summary>
    private static SceneObjectPart NewPart(SchedulerHarness h, UUID uuid, UUID owner, Vector3 at)
    {
        var part = new SceneObjectPart(owner, PrimitiveBaseShape.Default, Vector3.Zero, Quaternion.Identity, Vector3.Zero)
        {
            Name = PrimName,
            UUID = uuid,
            Scale = Vector3.One,
        };
        var group = new SceneObjectGroup(part);
        h.Scene.AddNewSceneObject(group, false);
        group.AbsolutePosition = at;
        Require(h.Scene.GetSceneObjectPart(uuid) != null, "the scene does not resolve " + uuid);
        return part;
    }

    /// <summary>The viewer-side link the layouts' pre-linked sets start
    /// with: `LinkToGroup`'s single-argument form, the append, which fires
    /// no event of its own.</summary>
    private static void LinkInto(SceneObjectPart root, SceneObjectPart child)
    {
        Require(root.ParentGroup != null, "the root is not in the scene");
        Require(child.ParentGroup != null, "the child is not in the scene");
        root.ParentGroup.LinkToGroup(child.ParentGroup);
        Require(child.LinkNum > 1, "the child did not take a link number");
    }

    /// <summary>The aux script's rez and its tap.</summary>
    private static (string Role, UUID Item, string Identity, EventTap Tap) AuxRez(
        SchedulerHarness h, SceneObjectPart part, string role, string source)
    {
        UUID item = h.RezScriptInto(part, source);
        return (role, item, role == "aux" ? "AUX" : "AUX2", new EventTap(h, item));
    }

    private static string DiagnoseAux(
        SchedulerHarness h, List<(string Role, UUID Item, string Identity, EventTap Tap)> auxItems)
        => string.Join(" ", auxItems.Select(a => $"{a.Role}={h.RunStateOf(a.Item)}"));

    /// <summary>The caller's expected channel-0 lines: `done`, then one
    /// `changed` line per posted mask.</summary>
    private static List<string> wantSaidCaller(LinkSection section)
    {
        var want = new List<string> { "CALLER done" };
        want.AddRange(section.CallerFires.Select(mask => "CALLER changed " + mask));
        return want;
    }

    /// <summary>One aux role's expected channel-0 lines: `ready`, then one
    /// `changed` line per posted mask.</summary>
    private static List<string> wantSaidAux(LinkSection section, string identity)
    {
        int[] fires = identity == "AUX" ? section.AuxFires : section.Aux2Fires;
        var want = new List<string> { identity + " ready" };
        want.AddRange(fires.Select(mask => identity + " changed " + mask));
        return want;
    }

    /// <summary>One role's attributed says, in order, against its expected
    /// lines: every channel-0 line of the role, in the run's own order, and
    /// the whole of it — a missing, an extra or an out-of-order line fails
    /// the run here, before any of it is written.</summary>
    private static List<(int Channel, string Message)> ExpectRole(
        List<(int Channel, string Message)> ch0, string prefix, List<string> want)
    {
        var attributed = ch0
            .Where(s => s.Message.StartsWith(prefix + " ", StringComparison.Ordinal))
            .ToList();
        var got = attributed.Select(s => s.Message).ToList();
        Require(
            got.SequenceEqual(want),
            $"the {prefix} script said [{string.Join(", ", got)}], the run's own expectation is [{string.Join(", ", want)}]");
        return attributed;
    }

    /// <summary>One role's run lines and its says: the state and the queue
    /// the settled run reads, the posted masks in order, and every attributed
    /// line it said, as hex.</summary>
    private static void WriteRole(
        StringBuilder sb, SchedulerHarness h, EventTap tap, UUID item, string role,
        List<(int Channel, string Message)> said)
    {
        Line(sb, "run " + role + " state " + h.RunStateOf(item) + " queue " + tap.Queue().Count);
        Line(sb, "fires " + role + " " + (tap.ChangedMasks.Count == 0
            ? "none"
            : string.Join(",", tap.ChangedMasks)));
        foreach (var (channel, message) in said)
        {
            Require(channel == 0, "a role line carries channel " + channel);
            Line(sb, "say " + role + " 0 " + Hex(Encoding.UTF8.GetBytes(message)));
        }
    }

    /// <summary>One part's structure line: the part's own UUID, its
    /// `LinkNum` and its group's root UUID, read after the run.</summary>
    private static void WriteStructure(StringBuilder sb, SceneObjectPart part)
    {
        Require(part.ParentGroup != null, "the part left no group");
        Line(sb, "link part " + part.UUID + " num " + part.LinkNum
            + " root " + part.ParentGroup.RootPart.UUID);
    }
}