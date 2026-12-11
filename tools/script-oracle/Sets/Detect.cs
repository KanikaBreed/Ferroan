// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// detect.txt: P4.19a's detect record (P4.5's script). A presence the scene knows
// touches the prim through the scene's own grab path, so the engine builds the
// detect record itself, and the script messages itself with llMessageLinked, so
// the link message arrives with the empty detect array the engine gives it. The
// file carries both layers: the detect records each posted event holds, and what
// the script's llDetected* getters read of it — the touch reads of the one
// record, and the link message's reads of index 0 of an empty array, which are
// out of range. detect.lsl is the script. The Rust compare in
// crates/ferroan-scripting/src/detect.rs matches the file.

namespace Ferroan.ScriptOracle;

internal static partial class Program
{
    private sealed class DetectSet : RecordingSet
    {
        public override string Name => "detect";

        public override string Record(string revision, bool yengine) => RunDetect(revision, yengine);

        public override IEnumerable<(string Name, string Text)> Inputs =>
            new[] { ("detect.lsl", DetectScript) };
    }

    // The detect run's toucher (P4.19a): a presence the scene knows, so the touch
    // record's key and owner are its agent id and its name and group are the
    // presence's (Helpers.cs Populate, PhloxEngine.cs BuildTouchDetectParams).
    private static readonly UUID ToucherId = new("00000000-0000-0000-0000-000000005555");
    private static readonly Vector3 ToucherAt = new(12.5f, 45f, 23f);

    // P4.5's detect script (P4.19a): what a touch carries and what a link message
    // carries. touch_start reads index 0 of the one record the touch posted; the
    // script then messages itself, and link_message reads index 0 of the empty
    // array the message posted, which is out of range (GetDetect, LSLSystemAPI.cs
    // 5196-5211, answers TOUCH_INVALID_FACE and TOUCH_INVALID_TEXCOORD there).
    private const string DetectScript =
        "// P4.5's detect script: what a touch carries and what a link message carries.\n"
        + "default\n{\n"
        + "    touch_start(integer num_detected)\n    {\n"
        + "        llSay(0, \"touch key \" + llDetectedKey(0));\n"
        + "        llSay(0, \"touch owner \" + llDetectedOwner(0));\n"
        + "        llSay(0, \"touch linknum \" + (string)llDetectedLinkNumber(0));\n"
        + "        llSay(0, \"touch face \" + (string)llDetectedTouchFace(0));\n"
        + "        llSay(0, \"touch st \" + (string)llDetectedTouchST(0));\n"
        + "        llSay(0, \"touch uv \" + (string)llDetectedTouchUV(0));\n"
        + "        llMessageLinked(LINK_SET, 257, \"detect\", NULL_KEY);\n"
        + "    }\n"
        + "    link_message(integer sender_num, integer num, string str, key id)\n    {\n"
        + "        llSay(0, \"link face \" + (string)llDetectedTouchFace(0));\n"
        + "        llSay(0, \"link st \" + (string)llDetectedTouchST(0));\n"
        + "        llSay(0, \"link uv \" + (string)llDetectedTouchUV(0));\n"
        + "        llSay(0, \"link key \" + llDetectedKey(0));\n"
        + "        llSay(0, \"link owner \" + llDetectedOwner(0));\n"
        + "        llSay(0, \"link linknum \" + (string)llDetectedLinkNumber(0));\n"
        + "    }\n"
        + "}\n";

    // ── The detect record ─────────────────────────────────────────────────────

    // P4.19a: the P4.5 detect script on Phlox. A touch goes through the scene's own
    // grab path, so the engine builds the detect record itself (BuildTouchDetectParams
    // and ConvertDetectParams, PhloxEngine.cs 1168-1189 and 2477-2510); the script's
    // llMessageLinked posts the link_message with the empty detect array the engine
    // gives it (LSLSystemAPI.cs 3076-3089). The file carries both layers: what each
    // posted event holds, and what the script's getters read of it.
    private static string RunDetect(string revision, bool yengine)
    {
        using var h = new SchedulerHarness(withYEngine: yengine);
        RequireEngines(h, yengine);

        var part = new SceneObjectPart(Owner, PrimitiveBaseShape.Default, Vector3.Zero, Quaternion.Identity, Vector3.Zero)
        {
            Name = PrimName,
            UUID = Source,
            Scale = Vector3.One,
        };
        var group = new SceneObjectGroup(part);
        h.Scene.AddNewSceneObject(group, false);
        group.AbsolutePosition = PrimAt;

        // A presence the scene knows, so BuildTouchDetectParams takes the Populate path:
        // the record's key and owner are the toucher's agent id, and its name, group and
        // position come from the presence (Helpers.cs Populate).
        var presence = SceneHelpers.AddScenePresence(h.Scene, ToucherId);
        presence.AbsolutePosition = ToucherAt;
        if (Vector3.Distance(presence.AbsolutePosition, ToucherAt) > 0.01f)
            throw new InvalidOperationException("toucher " + ToucherId + " is at " + presence.AbsolutePosition + ", not " + ToucherAt);
        var toucher = (TestClient)presence.ControllingClient;

        // The surface data a viewer's touch carries: the region reads it from the grab's
        // SurfaceTouchEventArgs, and DetectParams' write-only setter copies it into the
        // record (Helpers.cs). Null would leave the TOUCH_INVALID defaults; the run gives
        // real values so the record shows the copy, and the out-of-range link_message reads
        // show the defaults the row names.
        var surface = new SurfaceTouchEventArgs
        {
            FaceIndex = 2,
            STCoord = new Vector3(0.25f, 0.75f, 0f),
            UVCoord = new Vector3(0.5f, 0.25f, 0f),
        };

        string source = DetectScript;
        UUID item = h.RezScriptInto(part, source);
        var tap = new EventTap(h, item);
        if (!tap.PumpUntil(() => tap.Finished(SupportedEventList.Events.STATE_ENTRY) && h.RunStateOf(item) == "Waiting", Cap))
            throw new InvalidOperationException("the detect script did not finish state_entry: " + h.Diagnose(item));

        // The scene's own touch path: EventManager.TriggerObjectGrab into the engine's
        // OnObjectGrab (PhloxEngine.cs 1115-1127). Both this post and the link message the
        // handler raises go on the engine's pool lane, and this tap pumps one item, so the
        // run waits for the lane to empty before it pumps (Program.LanesDrained: a pump
        // that ran a handler before the lane had posted it would run it before the tap
        // wrapped its Completed). Bounded: a post that never lands stops the run there.
        h.Scene.EventManager.TriggerObjectGrab(part.LocalId, part.LocalId, Vector3.Zero, toucher, surface);
        LanesDrained(h.Engine);
        if (!tap.PumpUntil(() => tap.Finished(SupportedEventList.Events.TOUCH_START) && h.RunStateOf(item) == "Waiting", Cap))
            throw new InvalidOperationException("the touch did not finish: " + h.Diagnose(item));

        // The script's own llMessageLinked posted link_message while the touch ran, so the
        // lane is waited for again before the pump that runs it.
        LanesDrained(h.Engine);
        if (!tap.PumpUntil(() => tap.Finished(SupportedEventList.Events.LINK_MESSAGE) && h.RunStateOf(item) == "Waiting", Cap))
            throw new InvalidOperationException("the link message did not finish: " + h.Diagnose(item));
        // A fixed window after it, so an event that comes later is recorded too.
        tap.PumpFor(TimeSpan.FromMilliseconds(500));
        if (h.RunStateOf(item) != "Waiting")
            throw new InvalidOperationException("the detect script is " + h.RunStateOf(item));

        var sb = new StringBuilder();
        Line(sb, "pin " + revision);
        Line(sb, "engine " + h.Engine.Name);
        Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(source))));
        Line(sb, "prim " + PrimName + " " + Source + " owner " + Owner + " at " + V(PrimAt));
        Line(sb, "toucher " + ToucherId + " at " + V(ToucherAt));
        foreach (string e in tap.Log) Line(sb, "event " + e);
        foreach (PostedEvent evt in tap.Seen())
        {
            if (evt.EventType != SupportedEventList.Events.TOUCH_START
                && evt.EventType != SupportedEventList.Events.LINK_MESSAGE) continue;
            // The row names the empty detect array, so the recording tells an empty
            // array from none at all: the engine's own post path always carries one
            // (llMessageLinked builds new DetectParams[0], LSLSystemAPI.cs 3076-3089,
            // and ConvertDetectParams, PhloxEngine.cs 2477-2479, turns even a null into
            // Array.Empty), so a null here would mean the post did not come through that
            // path. Record which of the two it is; never write none as the empty array.
            string count = evt.DetectVars == null
                ? "null"
                : evt.DetectVars.Length.ToString(CultureInfo.InvariantCulture);
            Line(sb, "detect " + evt.EventType + " " + count);
            DetectVariables[] vars = evt.DetectVars ?? Array.Empty<DetectVariables>();
            for (int i = 0; i < vars.Length; i++)
            {
                DetectVariables d = vars[i];
                Line(sb, "detect " + evt.EventType + " " + i
                     + " key " + (d.Key ?? "(null)")
                     + " owner " + (d.Owner ?? "(null)")
                     + " group " + (d.Group ?? "(null)")
                     + " linknum " + d.LinkNumber
                     + " face " + d.TouchFace
                     + " st " + V3(d.TouchST)
                     + " uv " + V3(d.TouchUV));
            }
        }
        foreach (var (channel, message) in h.SaidOn) Line(sb, "said " + channel + " " + Hex(Encoding.UTF8.GetBytes(message)));
        Line(sb, "queue " + tap.Queue().Count);
        return sb.ToString();
    }

    /// <summary>A vector as one comma-separated token, so a detect line's fields stay unambiguous.</summary>
    private static string V3(Vector3 v) => F(v.X) + "," + F(v.Y) + "," + F(v.Z);
}