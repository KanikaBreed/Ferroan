// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// object-rez.txt: Q450c (P4.G6.4c), the object_rez channel. Five runs of the
// pin's own post, each its own harness, each posting `object_rez` through the
// door `PostObjectRez` uses and no other:
// `m_ScriptEngine.PostObjectEvent(m_host.LocalId, new EventParams("object_rez",
// new object[] { rootKey }, new DetectParams[0]))` (LSLSystemAPI.cs 6418-6423
// at Pin10 7dbaf74dd6, the post at 6420). That door is the engine's own
// `PhloxEngine.PostObjectEvent`, which defers the post to the named prim's pool
// lane and walks that prim's task inventory there (`DrainPrimLane`,
// PhloxEngine.cs 1968-2059, the walk at 2036-2044), so what the recording holds
// is the core's delivery and not a harness stand-in for it.
//
// The post is made directly rather than through a rez, for two reasons. The
// row's proof does not need a rez — Q450a's wall C records that this half of
// `PostObjectRez` reaches only `PostObjectEvent` and `OfferToOtherEngines` and
// no asset service — and the direct post is the stronger of the two.
// `PostObjectRez`'s second half is `OfferToOtherEngines` (6422, the body at
// 3101-3127), which lists the region's other `IScriptEngine` modules and offers
// each of the prim's script items to them, and it returns without listing
// anything when the region has no other engine (3107's own early return, over
// the doc above it: "With no other engine (a Phlox-only region) nothing is
// listed or posted"). A Ferroan region is that region: it starts no YEngine
// script at all (`RegionScriptOutcome::YEngineOnly`, D125), so the offer has
// nothing to offer to and this recording carries the post half alone. And a rez
// would leave the key unrecordable: `Scene.RezObject` ends with `ResetIDs`, so
// the rezzed root's key is random per run and the Q450d `script-rez` set can
// only hold `id != NULL_KEY`, where a post this set makes names a fixed key the
// handler reads back, so the recording pins the payload's bytes and not only
// its nullness.
//
// - posting: one part holding one script with an `object_rez` handler. The post
//   names that part, the handler runs, and the recording holds the event line,
//   the post's own argument, the empty detect array the call builds
//   (`new DetectParams[0]`, which `ConvertDetectParams` answers as an empty
//   array, PhloxEngine.cs 2477-2479), the key the handler read back as a said
//   line, and the empty queue.
// - no-handler: the same post to a part whose one script has no `object_rez`.
//   The pin queues the post and its delivery drops it for want of a handler
//   (`ProcessEventQueue`'s `FindEventHandler` null,
//   PhloxExecutionScheduler.cs 1811-1813), so the recording holds
//   `OBJECT_REZ dropped` and the script says nothing more. A delivery that
//   ignored the handler mask would run it here.
// - two-scripts: one part holding three scripts, started one at a time so their
//   entries are in a fixed order — two with the handler and one without. One
//   post reaches all three: the two handlers each run it and the handler-less
//   one drops it. That is what "every script of the calling prim" means, and a
//   delivery to the calling script alone would not match it.
// - other-prim: two parts of the scene, each holding a handler script. The post
//   names the first; the second's script hears nothing inside the window the run
//   holds open after it.
// - sibling: a two-prim linkset, a handler script in the root and one in the
//   child, linked as the region links them (`LinkToGroup`, the recipe the
//   P4.19e link set uses). The post names the root. The child's script hears
//   nothing: `PostObjectRez`'s own doc says the event fires in the prim of the
//   script that called and "not in other linked prims" (6411-6416), and a
//   delivery that fanned out over the group would match this section's silence
//   with no other case in the set to contradict it.
//
// Lines, per section: `section`, `engine`, then per script `script <tag>`,
// `asset <tag>`, `item <tag>` and `prim <tag>` (the part's own pinned uuid; the
// local id the post names is the harness's to draw and is not recorded), then
// `post <tag> <key>` — the part the post named and the key it carried, both
// pinned — then per script the tap's `event <tag> <TYPE> ran|dropped` lines in
// completion order, one `detect <tag> OBJECT_REZ <count>` and one
// `args <tag> OBJECT_REZ <text>` per OBJECT_REZ post that script saw, the
// global `said <channel> <hex>` lines in arrival order, then per script
// `state <tag>` and `queue <tag> <count>`. The tags are the three sources'
// roles: `first` and `second` are the two handlers, which say a different marker
// so a fan-out over one part tells the two scripts apart, and `bare` is the
// script with no handler.
//
// Every script is rezzed under a fixed item and asset key of the row's key
// space, one per script and not one per set, for the reason the creation set
// records: the loader's bytecode cache is a file keyed on the asset id, so a
// script rezzed on an earlier script's key runs the earlier script. The posted
// key names no item and no asset, which is what makes it free to record.

namespace Ferroan.ScriptOracle;

using Detect = OpenSim.Region.ScriptEngine.Shared.DetectParams;
using Queued = OpenSim.Region.ScriptEngine.Shared.EventParams;

internal static partial class Program
{
    private sealed class ObjectRezSet : RecordingSet
    {
        public override string Name => "object-rez";

        public override string Record(string revision, bool yengine) => RunObjectRez(revision, yengine);

        public override IEnumerable<(string Name, string Text)> Inputs =>
            new[]
            {
                ("object-rez-first.lsl", FirstScript),
                ("object-rez-second.lsl", SecondScript),
                ("object-rez-bare.lsl", BareScript),
            };
    }

    // ── The scripts ──────────────────────────────────────────────────────────

    // The two handlers. Each says its own marker beside the key it read, so a
    // section whose part holds both tells the two scripts apart in the said
    // lines, and the key's own text is the payload's proof: the engine interns
    // the post's argument as a key and prints what it holds, so a post that
    // carried the bytes in another order, or none, answers a different line.
    private const string FirstScript =
        "// Q450c: the first object_rez handler of a prim.\n"
        + "default\n{\n"
        + "    state_entry()\n    {\n        llSay(0, \"entered\");\n    }\n"
        + "    object_rez(key id)\n    {\n        llSay(0, \"a rez \" + (string)id);\n    }\n"
        + "}\n";

    private const string SecondScript =
        "// Q450c: the second object_rez handler of a prim.\n"
        + "default\n{\n"
        + "    state_entry()\n    {\n        llSay(0, \"entered\");\n    }\n"
        + "    object_rez(key id)\n    {\n        llSay(0, \"b rez \" + (string)id);\n    }\n"
        + "}\n";

    // The script with no `object_rez`: the post still reaches its queue and the
    // delivery drops it (PhloxExecutionScheduler.cs 1811-1813), which the recording
    // holds as `OBJECT_REZ dropped`.
    private const string BareScript =
        "// Q450c: a script of the prim with no object_rez handler.\n"
        + "default\n{\n"
        + "    state_entry()\n    {\n        llSay(0, \"entered\");\n    }\n"
        + "}\n";

    // ── The row's key space ───────────────────────────────────────────────────

    // Four spaces inside the row's own range, each an eight-digit prefix and a
    // four-digit slot — twelve hex digits, the width the last group of a uuid
    // holds and what `ObjectRezKey` guards: the script assets (0000450d), the
    // script items (0000450e), the posted roots (0000450f) and the parts
    // (00004510). The shape is the Q450b set's, whose two spaces are 0000450b
    // and 0000450c (`OnRez.cs` 136-137), so none of the four collides with it;
    // every key of all four was checked against `fixtures/`, `tools/`, `crates/`
    // and `docs/` before the first generate run.
    private const string ObjectRezPrefix = "00000000-0000-0000-0000-";

    private static UUID ObjectRezKey(string tail)
    {
        // Twelve hex digits, which is what the last group of a uuid holds. The
        // guard is here so a tail of the wrong width says which space it belongs
        // to and fails before a run starts, rather than surfacing as
        // `OpenMetaverse.UUID`'s own `FormatException` from wherever the run
        // happened to be — the shape this set's first generate run paid for.
        if (tail.Length != 12)
        {
            throw new InvalidOperationException(
                $"script oracle: the object_rez key space's tail {tail} is {tail.Length} hex digits, not 12");
        }
        return new(ObjectRezPrefix + tail);
    }

    private static string Slot(string space, int slot) =>
        space + slot.ToString("D4", CultureInfo.InvariantCulture);

    private static UUID ObjectRezAsset(int slot) => ObjectRezKey(Slot("0000450d", slot));

    private static UUID ObjectRezItem(int slot) => ObjectRezKey(Slot("0000450e", slot));

    /// <summary>The posted key: the rezzed root's key the pin's call would carry
    /// (LSLSystemAPI.cs 6420, the argument `RezObjectInternal` builds at 6443),
    /// fixed here so the recording can name it.</summary>
    private static UUID ObjectRezRoot(int slot) => ObjectRezKey(Slot("0000450f", slot));

    private static UUID ObjectRezPart(int slot) => ObjectRezKey(Slot("00004510", slot));

    // ── The runs ──────────────────────────────────────────────────────────────

    private static string RunObjectRez(string revision, bool yengine)
    {
        var sb = new StringBuilder();
        Line(sb, "pin " + revision);
        RunPosting(sb, yengine);
        RunNoHandler(sb, yengine);
        RunTwoScripts(sb, yengine);
        RunOtherPrim(sb, yengine);
        RunSibling(sb, yengine);
        return sb.ToString();
    }

    /// <summary>One script of a section: the part holding it, its two pinned
    /// keys, the source the recording hashes and the tap that watches its
    /// events.</summary>
    private sealed class Cast
    {
        public Cast(string tag, string source, SceneObjectPart part, UUID asset, UUID item)
        {
            Tag = tag;
            Source = source;
            Part = part;
            Asset = asset;
            Item = item;
        }

        public string Tag { get; }
        public string Source { get; }
        public SceneObjectPart Part { get; }
        public UUID Asset { get; }
        public UUID Item { get; }
        public EventTap Tap { get; set; }
    }

    /// <summary>A part the scene holds, built under a pinned uuid the way the
    /// rez and link sets build theirs.</summary>
    private static SceneObjectPart AddPart(SchedulerHarness h, UUID uuid, Vector3 at)
    {
        var part = new SceneObjectPart(Owner, PrimitiveBaseShape.Default, Vector3.Zero, Quaternion.Identity, Vector3.Zero)
        {
            Name = PrimName,
            UUID = uuid,
            Scale = Vector3.One,
        };
        var group = new SceneObjectGroup(part);
        h.Scene.AddNewSceneObject(group, false);
        group.AbsolutePosition = at;
        return part;
    }

    /// <summary>One script added to a part under the section's pinned keys and
    /// started through the pin's singular `CreateScriptInstance` door
    /// (SceneObjectPartInventory.cs 649-657), with the arguments
    /// `SceneGraph.DuplicateObject` passes a duplicated group's plural door: the
    /// start parameter 0, `postOnRez` false and the state source `NewRez` 1
    /// (SceneGraph.cs 2266, the enum at IScriptInstance.cs 37-46).
    /// `postOnRez` false keeps this set's trace to the events it is about — the
    /// load raises `state_entry` and nothing else, so an `ON_REZ` line here
    /// would be Q450b's and not this row's — and `NewRez`'s `ArrivalChange` is
    /// the switch's `default`, 0 (PhloxExecutionScheduler.cs 619-638, the
    /// `RegionStart` case at 624-625), so no changed is posted either. The two
    /// doors that post more are the agent-inventory rez's, which passes `true`
    /// under its "Fire on_rez" comment (InventoryAccessModule.cs 1113-1114) and
    /// the scripted rez's, which passes the call's parameter with source
    /// `ScriptedRez` 3 (Scene.Inventory.cs 3472 and 3537); the fresh region
    /// start's, `false` with source `RegionStart` 0 (Scene.Inventory.cs 75), is
    /// the third. Q450b's `onrez` set records all three.</summary>
    private static void StartScript(SchedulerHarness h, SceneObjectPart part, Cast cast)
    {
        TaskInventoryHelpers.AddScript(h.Scene.AssetService, part, cast.Item, cast.Asset, "script", cast.Source);
        // The singular door, because the plural one is wrong for a prim that
        // holds more than one script: it walks every script of the inventory and
        // starts each (`SceneObjectPartInventory.cs` 369-387, the loop at 381-384)
        // and `CreateScriptInstance` does not skip one already running (454-456),
        // so this section's second script would have started the first again. The
        // singular door is the region's own for a script rezzed into a prim that
        // is already running (`Scene.Inventory.cs` 2731-2732, inside
        // `RezNewScript`), and the pin's own cross-engine test uses it for a
        // script added beside a running one (`Sets/Listens.cs` 965).
        // Nothing below asserts on its answer, because the answer carries none:
        // 649-657 hands the item to the internal door and returns true, and the
        // internal one stores a script error for an item that is not in the
        // inventory and returns without one (660-678, the `else` at 669-677).
        // `StartAll` proves the start by the effect instead.
        part.Inventory.CreateScriptInstance(cast.Item, 0, false, h.Engine.Name, 1);
    }

    /// <summary>Tap one script and pump every tap in the group until its
    /// `state_entry` ran and it waits. One script at a time, so the entries'
    /// said lines are in a fixed order and no tap watches an event of a script
    /// the group has not started yet.
    ///
    /// The timeout's diagnostic reads the harness's own prim for its inventory
    /// line (`SchedulerHarness.Diagnose` 366-381, the `invItem=` field at 380
    /// asking `Prim.Inventory`), and every section's scripts live on a part this set
    /// adds beside it, so that one field says MISSING for a script that is in
    /// fact in its part. The other fields — the loader's queues, the interpreter,
    /// the run state, what the script said — are the harness's own and read true;
    /// the missing-item case is proved by `StartAll`'s count and not by this
    /// line.</summary>
    private static void PumpEntry(SchedulerHarness h, List<EventTap> group, Cast cast)
    {
        cast.Tap = new EventTap(h, cast.Item);
        group.Add(cast.Tap);
        Require(cast.Tap.PumpGroupUntil(group,
                () => cast.Tap.Finished(SupportedEventList.Events.STATE_ENTRY)
                      && h.RunStateOf(cast.Item) == "Waiting",
                Cap),
            $"the {cast.Tag} script did not finish state_entry: {h.Diagnose(cast.Item)}");
    }

    /// <summary>Start and pump every script of a section, one at a time. Each
    /// script's own `state_entry` runs and it waits before the next starts, so
    /// the entries' said lines are in the order the run started them and no tap
    /// watches a script the group has not started yet.
    ///
    /// The count at the end is what the plural door's restart would move, and
    /// what a start that ran a script twice would carry: one `state_entry` per
    /// script, counted on the tap that watched it. It is the assertion the
    /// singular door's uninformative answer cannot stand in for.</summary>
    private static void StartAll(SchedulerHarness h, List<EventTap> group, List<Cast> casts)
    {
        foreach (Cast cast in casts)
        {
            StartScript(h, cast.Part, cast);
            PumpEntry(h, group, cast);
        }
        foreach (Cast cast in casts)
        {
            int entries = cast.Tap.Seen().Count(e => e.EventType == SupportedEventList.Events.STATE_ENTRY);
            Require(entries == 1,
                $"the {cast.Tag} script ran state_entry {entries} times, not once: "
                + "a start that also restarted an earlier script would carry a second");
        }
    }

    /// <summary>The post itself: the engine's own door, with the key as the
    /// pin's call passes it — the text of the root's uuid
    /// (`LSLSystemAPI.cs` 6420) — and the empty detect array the call builds.</summary>
    private static void PostObjectRez(SchedulerHarness h, SceneObjectPart part, UUID key)
    {
        var parms = new Queued("object_rez",
            new object[] { key.ToString().ToLowerInvariant() },
            new Detect[0]);
        Require(h.Engine.PostObjectEvent(part.LocalId, parms),
            $"the engine refused the object_rez post for local id {part.LocalId}");
        // The post goes on the engine's pool lane: `PostObjectEvent` defers it
        // with `ThreadPool.UnsafeQueueUserWorkItem(DrainPrimLane, localID)`
        // (PhloxEngine.cs 2014) and the lane hands the one `EventParams` to
        // every LSL item of that prim (2036-2044). So the run waits for the lane
        // to empty before it pumps, as the detect set does before its touch
        // (`Program.LanesDrained`: a pump that ran a handler before the lane had
        // posted it would run it before the tap wrapped its `Completed`).
        // Bounded: a post that never lands stops the run there.
        LanesDrained(h.Engine);
    }

    /// <summary>Pump the whole group until every script of
    /// <paramref name="posted"/> has seen its `object_rez` complete — run or
    /// dropped — and waits, then hold a fixed window open so a late delivery is
    /// recorded and a silence is a silence held inside a window rather than one
    /// taken before it could land. The scripts of <paramref name="casts"/> the
    /// post did not name are held to waiting only: their silence is what a
    /// section records.</summary>
    private static void Settle(
        SchedulerHarness h,
        List<EventTap> group,
        List<Cast> casts,
        List<Cast> posted)
    {
        Require(group[0].PumpGroupUntil(group,
                () => posted.All(cast => cast.Tap.Finished(SupportedEventList.Events.OBJECT_REZ)
                                         && h.RunStateOf(cast.Item) == "Waiting"),
                Cap),
            "the object_rez posts did not run their course: "
            + string.Join(", ", posted.Select(cast => cast.Tag + " " + h.RunStateOf(cast.Item))));
        foreach (EventTap tap in group)
            tap.PumpGroupFor(group, TimeSpan.FromMilliseconds(500));
        foreach (Cast cast in casts)
            Require(h.RunStateOf(cast.Item) == "Waiting",
                $"the {cast.Tag} script is {h.RunStateOf(cast.Item)}, not Waiting");
    }

    /// <summary>What one section recorded.</summary>
    private static void AppendSection(
        StringBuilder sb,
        SchedulerHarness h,
        string section,
        List<Cast> casts,
        Cast postedTo,
        UUID key)
    {
        Line(sb, "section " + section);
        Line(sb, "engine " + h.Engine.Name);
        foreach (Cast cast in casts)
        {
            Line(sb, "script " + cast.Tag + " " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(cast.Source))));
            Line(sb, "asset " + cast.Tag + " " + cast.Asset);
            Line(sb, "item " + cast.Tag + " " + cast.Item);
            Line(sb, "prim " + cast.Tag + " " + cast.Part.UUID);
        }
        Line(sb, "post " + postedTo.Tag + " " + key.ToString().ToLowerInvariant());
        foreach (Cast cast in casts)
            foreach (string e in cast.Tap.Log)
                Line(sb, "event " + cast.Tag + " " + e);
        foreach (Cast cast in casts)
            foreach (PostedEvent evt in cast.Tap.Seen())
            {
                if (evt.EventType != SupportedEventList.Events.OBJECT_REZ) continue;
                // The empty detect array the call builds, told from no array at
                // all, as the link set does: the engine's own post path always
                // carries one, so a null here would mean the post did not come
                // through `PostObjectEvent`.
                Line(sb, "detect " + cast.Tag + " OBJECT_REZ "
                             + (evt.DetectVars == null
                                 ? "null"
                                 : evt.DetectVars.Length.ToString(CultureInfo.InvariantCulture)));
                object[] args = evt.Args ?? Array.Empty<object>();
                Require(args.Length == 1,
                    $"the {cast.Tag} OBJECT_REZ event carries {args.Length} params, not one");
                Line(sb, "args " + cast.Tag + " OBJECT_REZ " + args[0]);
            }
        foreach (var (channel, message) in h.SaidOn)
        {
            Require(channel == 0, $"the {section} section said on channel {channel}");
            Line(sb, "said " + channel + " " + Hex(Encoding.UTF8.GetBytes(message)));
        }
        foreach (Cast cast in casts)
            Line(sb, "state " + cast.Tag + " " + h.RunStateOf(cast.Item));
        foreach (Cast cast in casts)
            Line(sb, "queue " + cast.Tag + " " + cast.Tap.Queue().Count.ToString(CultureInfo.InvariantCulture));
    }

    // ── The five sections ─────────────────────────────────────────────────────

    private static void RunPosting(StringBuilder sb, bool yengine)
    {
        using var h = new SchedulerHarness(cfg => cfg.AddConfig("Chat"), withYEngine: yengine);
        RequireEngines(h, yengine);
        SceneHelpers.SetupSceneModules(h.Scene, h.Config, new ChatModule());

        var part = AddPart(h, ObjectRezPart(1), PrimAt);
        var cast = new Cast("first", FirstScript, part, ObjectRezAsset(1), ObjectRezItem(1));
        var taps = new List<EventTap>();
        var casts = new List<Cast> { cast };
        StartAll(h, taps, casts);
        UUID key = ObjectRezRoot(1);
        PostObjectRez(h, part, key);
        Settle(h, taps, casts, casts);
        AppendSection(sb, h, "posting", casts, cast, key);
    }

    private static void RunNoHandler(StringBuilder sb, bool yengine)
    {
        using var h = new SchedulerHarness(cfg => cfg.AddConfig("Chat"), withYEngine: yengine);
        RequireEngines(h, yengine);
        SceneHelpers.SetupSceneModules(h.Scene, h.Config, new ChatModule());

        var part = AddPart(h, ObjectRezPart(2), PrimAt);
        var cast = new Cast("bare", BareScript, part, ObjectRezAsset(2), ObjectRezItem(2));
        var taps = new List<EventTap>();
        var casts = new List<Cast> { cast };
        StartAll(h, taps, casts);
        UUID key = ObjectRezRoot(2);
        PostObjectRez(h, part, key);
        Settle(h, taps, casts, casts);
        AppendSection(sb, h, "no-handler", casts, cast, key);
    }

    private static void RunTwoScripts(StringBuilder sb, bool yengine)
    {
        using var h = new SchedulerHarness(cfg => cfg.AddConfig("Chat"), withYEngine: yengine);
        RequireEngines(h, yengine);
        SceneHelpers.SetupSceneModules(h.Scene, h.Config, new ChatModule());

        var part = AddPart(h, ObjectRezPart(3), PrimAt);
        var casts = new List<Cast>
        {
            new("first", FirstScript, part, ObjectRezAsset(3), ObjectRezItem(3)),
            new("second", SecondScript, part, ObjectRezAsset(4), ObjectRezItem(4)),
            new("bare", BareScript, part, ObjectRezAsset(5), ObjectRezItem(5)),
        };
        var taps = new List<EventTap>();
        StartAll(h, taps, casts);
        UUID key = ObjectRezRoot(3);
        PostObjectRez(h, part, key);
        Settle(h, taps, casts, casts);
        AppendSection(sb, h, "two-scripts", casts, casts[0], key);
    }

    private static void RunOtherPrim(StringBuilder sb, bool yengine)
    {
        using var h = new SchedulerHarness(cfg => cfg.AddConfig("Chat"), withYEngine: yengine);
        RequireEngines(h, yengine);
        SceneHelpers.SetupSceneModules(h.Scene, h.Config, new ChatModule());

        var near = AddPart(h, ObjectRezPart(4), PrimAt);
        var far = AddPart(h, ObjectRezPart(5), new Vector3(24.5f, 40f, 23f));
        var casts = new List<Cast>
        {
            new("first", FirstScript, near, ObjectRezAsset(6), ObjectRezItem(6)),
            new("second", SecondScript, far, ObjectRezAsset(7), ObjectRezItem(7)),
        };
        var taps = new List<EventTap>();
        StartAll(h, taps, casts);
        UUID key = ObjectRezRoot(4);
        PostObjectRez(h, near, key);
        Settle(h, taps, casts, new List<Cast> { casts[0] });
        AppendSection(sb, h, "other-prim", casts, casts[0], key);
    }

    private static void RunSibling(StringBuilder sb, bool yengine)
    {
        using var h = new SchedulerHarness(cfg => cfg.AddConfig("Chat"), withYEngine: yengine);
        RequireEngines(h, yengine);
        SceneHelpers.SetupSceneModules(h.Scene, h.Config, new ChatModule());

        var root = AddPart(h, ObjectRezPart(6), PrimAt);
        var child = AddPart(h, ObjectRezPart(7), new Vector3(14.5f, 40f, 23f));
        // The link, as the region makes it when the two prims are linked: the
        // child's group leaves the scene and its part joins the root's, the root
        // taking link 1 and the child link 2 (`SceneObjectGroup.LinkToGroup`
        // 4257, whose private body assigns the links at 4398 and 4434). The
        // assertion below is the link set's own (`Sets/Link.cs` 121-124), so a
        // scene that refuses the link fails here rather than recording a
        // linkset that is not one.
        root.ParentGroup.LinkToGroup(child.ParentGroup);
        Require(root.ParentGroup.PrimCount == 2 && root.ParentGroup.RootPart == root
                    && child.ParentGroup == root.ParentGroup && root.LinkNum == 1 && child.LinkNum == 2,
            "the linkset is not two prims at links 1 and 2: " + root.ParentGroup.PrimCount
            + " prims, root link " + root.LinkNum + ", child link " + child.LinkNum);

        var casts = new List<Cast>
        {
            new("first", FirstScript, root, ObjectRezAsset(8), ObjectRezItem(8)),
            new("second", SecondScript, child, ObjectRezAsset(9), ObjectRezItem(9)),
        };
        var taps = new List<EventTap>();
        StartAll(h, taps, casts);
        UUID key = ObjectRezRoot(5);
        PostObjectRez(h, root, key);
        Settle(h, taps, casts, new List<Cast> { casts[0] });
        AppendSection(sb, h, "sibling", casts, casts[0], key);
    }
}