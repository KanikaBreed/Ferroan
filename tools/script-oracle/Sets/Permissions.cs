// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// permissions.txt: P4.19h's permission grants: llTakeControls called with the
// mask empty, denied with the pin's text on DEBUG_CHANNEL; then the owner
// answers the pin's llRequestPermissions question with the bit asked for and
// the call proceeds, leaving the Control record the take writes.
// permissions.lsl is the script.

namespace Ferroan.ScriptOracle;

internal static partial class Program
{
    private sealed class PermissionsSet : RecordingSet
    {
        public override string Name => "permissions";

        public override string Record(string revision, bool yengine) => RunPermissions(revision, yengine);

        public override IEnumerable<(string Name, string Text)> Inputs =>
            new[] { ("permissions.lsl", PermissionsScript) };
    }

    // Where the owner stands for the permission run: the granter of the grant.
    private static readonly Vector3 GranterAt = new(12.5f, 46f, 23f);

    // P4.19h: the same gated call twice. state_entry reads the empty mask, calls
    // llTakeControls (denied), and asks the owner for PERMISSION_TAKE_CONTROLS;
    // run_time_permissions calls llTakeControls again, with the bit set.
    private const string PermissionsScript =
        "default\n{\n    state_entry()\n    {\n"
        + "        llSay(0, \"mask \" + (string)llGetPermissions());\n"
        + "        llTakeControls(CONTROL_LBUTTON, TRUE, FALSE);\n"
        + "        llRequestPermissions(llGetOwner(), PERMISSION_TAKE_CONTROLS);\n"
        + "    }\n"
        + "    run_time_permissions(integer mask)\n    {\n"
        + "        llSay(0, \"grant \" + (string)mask);\n"
        + "        llTakeControls(CONTROL_LBUTTON, TRUE, FALSE);\n"
        + "    }\n}\n";

    // ── The permission grants ─────────────────────────────────────────────────

    /// <summary>
    /// P4.19h: the same gated call twice. With the mask empty the pin refuses
    /// llTakeControls and shouts its text on DEBUG_CHANNEL (ShoutError,
    /// LSLSystemAPI.cs). The script then asks its owner for
    /// PERMISSION_TAKE_CONTROLS; the pin hooks the owner's client and sends the
    /// question (SendScriptQuestion, which the TestClient records), the owner
    /// answers with exactly what was asked (FireScriptAnswer, the viewer's
    /// ScriptAnswerYes path), and the pin grants the bit and posts
    /// run_time_permissions. The second llTakeControls proceeds and leaves the
    /// Control record (RuntimeState.MiscAttr.Control) the take writes. The
    /// granter line carries the granter the engine noted for the answer
    /// (NoteItemGrant notes it in the script's state), not the recorder's input
    /// constant, so the recording is evidence the pin attributed the grant to
    /// the owner that answered.
    /// </summary>
    private static string RunPermissions(string revision, bool yengine)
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

        // The owner answers as a resident, so the grant has a granter the scene knows.
        var granter = Viewer(h, Owner, GranterAt);

        UUID item = h.RezScriptInto(part, PermissionsScript);
        var tap = new EventTap(h, item);
        if (!tap.PumpUntil(
                () => tap.Finished(SupportedEventList.Events.STATE_ENTRY) && Questions(granter).Count > 0, Cap))
            throw new InvalidOperationException("the permission script did not finish state_entry: " + h.Diagnose(item));

        List<(UUID TaskID, UUID ItemID, int Question)> asked = Questions(granter);
        if (asked.Count != 1)
            throw new InvalidOperationException("the pin asked " + asked.Count + " questions, not one");
        (UUID taskID, UUID itemID, int question) = asked[0];
        if (taskID != Source || question != global::Phlox.ScriptEngine.SlConst.PERMISSION_TAKE_CONTROLS)
            throw new InvalidOperationException(
                "the question is not the prim's TAKE_CONTROLS request: " + taskID + " " + question);

        // The viewer allows exactly what the pin asked.
        granter.FireScriptAnswer(taskID, itemID, question);
        if (!tap.PumpUntil(() => tap.Finished(SupportedEventList.Events.RUN_TIME_PERMISSIONS), Cap))
            throw new InvalidOperationException("run_time_permissions did not run: " + h.Diagnose(item));
        // A fixed window after it, as the default run takes, so nothing later is left out.
        tap.PumpFor(TimeSpan.FromMilliseconds(500));
        if (h.RunStateOf(item) != "Waiting")
            throw new InvalidOperationException("the permission script is " + h.RunStateOf(item));

        // The Control record the proceeded call writes: controls, accept, pass_on.
        object state = h.StateOf(item) ?? throw new InvalidOperationException("the script has no state");
        var misc = (IDictionary)state.GetType().GetField("MiscAttributes")!.GetValue(state)!;
        int control = (int)RuntimeState.MiscAttr.Control;
        if (!misc.Contains(control))
            throw new InvalidOperationException("the granted call left no Control record");
        var record = (object[])misc[control]!;
        if (record.Length != 3)
            throw new InvalidOperationException("the Control record holds " + record.Length + " values, not three");

        // The granter the engine noted for the answer: PermsChange stores the
        // answering client's agent id on the item (LSLSystemAPI.cs 3317), and
        // GrantChanged notes the grant in the script's state through
        // NoteItemGrant (LSLSystemAPI.cs 1285). The granter line below carries
        // this observed value, not the recorder's input constant, so the
        // recording is evidence the pin attributed the grant to the owner that
        // answered; were the engine to attribute it elsewhere, the line would
        // record that and the match test's granter assertion would go red.
        object noted = state.GetType().GetField("PermsGranter")?.GetValue(state);
        string notedGranter = noted as string;
        if (string.IsNullOrEmpty(notedGranter))
            throw new InvalidOperationException("the engine noted no granter for the grant");

        var sb = new StringBuilder();
        Line(sb, "pin " + revision);
        Line(sb, "engine " + h.Engine.Name);
        Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(PermissionsScript))));
        Line(sb, "prim " + PrimName + " " + Source + " owner " + Owner + " at " + V(PrimAt));
        Line(sb, "granter " + notedGranter + " at " + V(GranterAt));
        foreach (string e in tap.Log) Line(sb, "event " + e);
        foreach (var (channel, message) in h.SaidOn) Line(sb, "said " + channel + " " + Hex(Encoding.UTF8.GetBytes(message)));
        Line(sb, "question " + taskID + " " + question);
        Line(sb, "answer " + question);
        Line(sb, "controls " + record[0] + " " + record[1] + " " + record[2]);
        Line(sb, "queue " + tap.Queue().Count);
        return sb.ToString();
    }

    /// <summary>The permission questions the pin sent to this viewer, as recorded.</summary>
    private static List<(UUID TaskID, UUID ItemID, int Question)> Questions(TestClient client)
    {
        lock (client.ScriptQuestions) return client.ScriptQuestions.ToList();
    }
}
