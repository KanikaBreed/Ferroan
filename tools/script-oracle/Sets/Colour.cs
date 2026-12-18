// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// colour.txt: Q499's colour, alpha and side-count recording (the P4.G12.5
// row), three sections over one script, one harness each:
//
// - box: a lone prim, the script in it as the group's root and its own host.
//   Every read and write of the row's eight functions on the part itself: the
//   side count, a face's colour and alpha, ALL_SIDES (the average of the
//   colours and the *sum* of the alphas, the two the pin spells differently),
//   a face past the count, a negative face that is not ALL_SIDES, the clamp,
//   the link selectors on a one-prim group, and a link number past the count.
// - linkset-root: a root and a child, the script in the group's root.
// - linkset-child: the same two prims, the script in the group's child.
//
// The two linkset sections are one run with the host moved, and between them
// and their scene-side reads the six link selectors are told apart. Every said
// line reads the *host*, so a selector that wrote the host changes a line and
// one that did not leaves it: LINK_ROOT, LINK_THIS and LINK_ALL_CHILDREN are
// proved by the pair (each changes the host in one section and leaves it in
// the other). The other three need the part the script cannot read, so each
// section also records the root's and the child's faces 0, 1 and 2 and their
// side counts after the run, and the link writes are aimed at one face each so
// that no later case overwrites an earlier selector's proof: face 0 belongs to
// LINK_SET, face 1 to LINK_ALL_OTHERS and face 2 to LINK_THIS, and the child's
// face 1 in the root section is LINK_ALL_OTHERS's own colour while the root's
// face 1 in the child section is.
//
// The answers are the script's own exact text (the pin's float spelling: sign,
// 24-bit significand, power of two), one llSay line per case on channel 0.
// colour.lsl is the script and colour-cases.txt the name and expression of
// every case, from the tool's one case list. The Rust compare in
// crates/ferroan-scene/src/frame/tests/colour_replay.rs replays the three
// sections on the Ferroan frame through the region-start path.
//
// The recording carries no queue line. A colour or an alpha write raises the
// pin's `TriggerScriptChangedEvent` (SceneObjectPart.cs 4751-4756) for a part
// whose scripts registered `changed`, so the queue this run leaves is the
// engine's event posting and not the row's subject; the row is what the script
// can read of the colour, the alpha and the side count, and what the scene
// holds after it.
//
// The link numbers are the literals of the constants the pin's compiler
// declares (DefaultConstants.cs 290-295 at Pin10 7dbaf74dd6): ALL_SIDES and
// LINK_SET are -1, LINK_ALL_OTHERS -2, LINK_ALL_CHILDREN -3, LINK_THIS -4 and
// LINK_ROOT 1. The script spells them as literals because Ferroan's own LSL
// front end carries no constant table for them, and the recording and the
// replay run the one source.

namespace Ferroan.ScriptOracle;

internal static partial class Program
{
    private sealed class ColourSet : RecordingSet
    {
        public override string Name => "colour";

        public override string Record(string revision, bool yengine) => RunColour(revision, yengine);

        public override IEnumerable<(string Name, string Text)> Inputs =>
            new[] { ("colour.lsl", ColourScript), ("colour-cases.txt", CasesText(ColourCases)) };
    }

    // ── The colour cases (Q499, the P4.G12.5 row) ────────────────────────────

    // The link-number literals, at the values the pin's compiler declares
    // (DefaultConstants.cs 290-295 at Pin10). Every one carries a `Colour`
    // prefix because every set is one partial class: `LinkSet` alone collides
    // with Link.cs's recording-set type of that name.
    private const int ColourAllSides = -1;
    private const int ColourLinkSet = -1;
    private const int ColourLinkAllOthers = -2;
    private const int ColourLinkAllChildren = -3;
    private const int ColourLinkThis = -4;
    private const int ColourLinkRoot = 1;

    // The write helpers. Each one writes and then reads the host's own answer
    // back, so the read-back is the write's proof: a write that landed nowhere
    // answers the value the case before it left, and a write that landed on the
    // wrong part answers that part's value. Every parameter is spelled with the
    // grammar's own type names — `integer`, not `int`: Phlox's TYPE rule
    // (`Source/InWorldz.Phlox/grammar/LSL.g4` 229-238, the same list at
    // `LSL.g` 336) has no `int`, and a script whose signature says one is a
    // compile error the loader drops silently, which is what the run's own
    // diagnosis below reports.
    private const string ColourHelpers =
        "string G(integer face)\n{\n    return V(llGetColor(face));\n}\n\n"
        + "string A(integer face)\n{\n    return F(llGetAlpha(face));\n}\n\n"
        + "string S()\n{\n    return (string)llGetNumberOfSides();\n}\n\n"
        + "string LS(integer link)\n{\n    return (string)llGetLinkNumberOfSides(link);\n}\n\n"
        + "string SC(vector c, integer face)\n{\n    llSetColor(c, face);\n    return V(llGetColor(face));\n}\n\n"
        + "string SA(float a, integer face)\n{\n    llSetAlpha(a, face);\n    return F(llGetAlpha(face));\n}\n\n"
        + "string LC(integer link, vector c, integer face)\n{\n    llSetLinkColor(link, c, face);\n    return V(llGetColor(face));\n}\n\n"
        + "string LA(integer link, float a, integer face)\n{\n    llSetLinkAlpha(link, a, face);\n    return F(llGetAlpha(face));\n}\n\n";

    // The three colours the link writes leave on faces 0, 1 and 2, one per
    // selector, each distinct on every component so a read of the wrong face,
    // of the wrong part or of the default answers different text.
    private const string FaceZero = "<0.0625,0.125,0.25>";
    private const string FaceOne = "<0.5,0.25,0.125>";
    private const string FaceTwo = "<0.125,0.5,0.25>";

    private static readonly (string Name, string Expr)[] ColourCases =
    {
        // The side count and the untouched entry.
        ("sides_initial", "S()"),
        ("colour_f0_initial", "G(0)"),
        ("colour_all_initial", "G(" + ColourAllSides + ")"),
        ("alpha_f0_initial", "A(0)"),
        ("alpha_all_initial", "A(" + ColourAllSides + ")"),
        // One face at a time: SetColor keeps the alpha and leaves the other
        // faces alone, so the three writes below are each proved by the reads
        // that follow them. Faces 0, 1 and 2 stay the ones the link writes
        // later aim at, and the scene reads record.
        ("set_f0_red", "SC(<1.0,0.0,0.0>, 0)"),
        ("get_f1_untouched", "G(1)"),
        ("alpha_f0_kept", "A(0)"),
        ("set_f1_green", "SC(<0.0,1.0,0.0>, 1)"),
        ("set_f2_blue", "SC(<0.0,0.0,1.0>, 2)"),
        // ALL_SIDES over three painted faces and three untouched ones: the
        // average, which no single face answers.
        ("get_all_mixed", "G(" + ColourAllSides + ")"),
        ("get_f0_mixed", "G(0)"),
        ("get_f3_default", "G(3)"),
        // A face past the count, and a negative face that is not ALL_SIDES.
        ("get_f6_past", "G(6)"),
        ("get_f45_past", "G(45)"),
        ("get_f_neg2", "G(" + ColourLinkAllOthers + ")"),
        ("set_f6_past", "SC(<0.5,0.5,0.5>, 6)"),
        ("get_f0_after_past", "G(0)"),
        ("set_neg2", "SC(<0.5,0.5,0.5>, " + ColourLinkAllOthers + ")"),
        ("get_f0_after_neg2", "G(0)"),
        // ALL_SIDES, then the clamp, then the alpha's own two rules.
        ("set_all_white", "SC(<1.0,1.0,1.0>, " + ColourAllSides + ")"),
        ("get_f0_after_all", "G(0)"),
        ("get_f5_after_all", "G(5)"),
        ("get_all_after_all", "G(" + ColourAllSides + ")"),
        ("clamp_high", "SC(<2.0,-1.0,0.5>, 0)"),
        ("get_f0_clamped", "G(0)"),
        ("set_alpha_f0", "SA(0.5, 0)"),
        ("get_colour_f0_kept", "G(0)"),
        ("set_alpha_past", "SA(0.25, 6)"),
        ("get_alpha_f0_kept", "A(0)"),
        ("set_alpha_all", "SA(0.75, " + ColourAllSides + ")"),
        ("get_alpha_f0", "A(0)"),
        ("get_alpha_f5", "A(5)"),
        ("get_alpha_all", "A(" + ColourAllSides + ")"),
        ("sides_after", "S()"),
        // The link selectors read as side counts: the numbers the six
        // selectors and the past-the-count number answer. LINK_SET sums both
        // prims in the two linkset sections and the one prim in the box
        // section, and a number past the prim count sums nothing.
        ("link_sides_this", "LS(" + ColourLinkThis + ")"),
        ("link_sides_root", "LS(" + ColourLinkRoot + ")"),
        ("link_sides_zero", "LS(0)"),
        ("link_sides_set", "LS(" + ColourLinkSet + ")"),
        ("link_sides_children", "LS(" + ColourLinkAllChildren + ")"),
        ("link_sides_others", "LS(" + ColourLinkAllOthers + ")"),
        ("link_sides_two", "LS(2)"),
        ("link_sides_past", "LS(99)"),
        ("link_sides_neg5", "LS(-5)"),
        // The link writes, each aimed at the one face its proof lives on and
        // each read back on the host. The last of them is the past-the-count
        // number, so the scene reads after the run also carry what it left
        // alone.
        ("link_root_colour", "LC(" + ColourLinkRoot + ", " + FaceZero + ", 0)"),
        ("link_root_alpha", "LA(" + ColourLinkRoot + ", 0.0625, 0)"),
        ("link_root_host", "G(0)"),
        ("link_children_colour", "LC(" + ColourLinkAllChildren + ", <0.25,0.5,0.75>, 1)"),
        ("link_children_host", "G(1)"),
        ("link_this_colour", "LC(" + ColourLinkThis + ", " + FaceTwo + ", 2)"),
        ("link_this_alpha", "LA(" + ColourLinkThis + ", 0.375, 2)"),
        ("link_this_host", "G(2)"),
        ("link_others_colour", "LC(" + ColourLinkAllOthers + ", " + FaceOne + ", 1)"),
        ("link_others_alpha", "LA(" + ColourLinkAllOthers + ", 0.1875, 1)"),
        ("link_others_host", "G(1)"),
        ("link_set_colour", "LC(" + ColourLinkSet + ", <0.75,0.75,0.75>, 0)"),
        ("link_set_alpha", "LA(" + ColourLinkSet + ", 0.5625, 0)"),
        ("link_set_host", "G(0)"),
        ("link_past_colour", "LC(99, <0.25,0.25,0.25>, 3)"),
        ("link_past_host", "G(3)"),
        ("link_past_sides", "LS(99)"),
        ("sides_final", "S()"),
    };

    // The script: the exact-text functions, the helpers, then one llSay line
    // per case in list order, as the scale and the vector cases are built.
    private static string ColourScript
    {
        get
        {
            var sb = new StringBuilder(ExactText);
            sb.Append(ColourHelpers);
            sb.Append("default\n{\n    state_entry()\n    {\n");
            foreach (var (name, expr) in ColourCases)
            {
                sb.Append("        llSay(0, \"").Append(name).Append(" \" + ").Append(expr).Append(");\n");
            }
            sb.Append("    }\n}\n");
            return sb.ToString();
        }
    }

    // The faces the two linkset sections record after their run.
    private static readonly int[] ColourReadFaces = { 0, 1, 2 };

    // ── The run ───────────────────────────────────────────────────────────────

    /// <summary>
    /// The three sections, one harness each: the lone prim, the linkset with
    /// the script in the root, and the same linkset with the script in the
    /// child. Every section is the same script on a different host, so the
    /// sections' answers tell the three states apart by name.
    /// </summary>
    private static string RunColour(string revision, bool yengine)
    {
        var sb = new StringBuilder();
        Line(sb, "pin " + revision);
        string scriptHash = Hex(SHA256.HashData(Encoding.UTF8.GetBytes(ColourScript)));

        // ── box: the lone prim, the script in it ──
        using (var h = ColourHarness(yengine))
        {
            var part = new SceneObjectPart(Owner, PrimitiveBaseShape.Default, Vector3.Zero, Quaternion.Identity, Vector3.Zero)
            {
                Name = PrimName,
                UUID = Source,
            };
            var group = new SceneObjectGroup(part);
            h.Scene.AddNewSceneObject(group, false);
            group.AbsolutePosition = PrimAt;
            var said = RunColourSection(h, part);
            Line(sb, "section box");
            Line(sb, "engine " + h.Engine.Name);
            Line(sb, "script " + scriptHash);
            WriteColourSaid(sb, said);
        }

        // ── linkset-root: the script in the group's root ──
        using (var h = ColourHarness(yengine))
        {
            var (root, child) = AddLinkedPair(h);
            var said = RunColourSection(h, root.RootPart);
            Line(sb, "section linkset-root");
            Line(sb, "engine " + h.Engine.Name);
            Line(sb, "script " + scriptHash);
            WriteColourSaid(sb, said);
            WriteColourScene(sb, "root", root.RootPart);
            WriteColourScene(sb, "child", child);
        }

        // ── linkset-child: the script in the group's child ──
        using (var h = ColourHarness(yengine))
        {
            var (root, child) = AddLinkedPair(h);
            var said = RunColourSection(h, child);
            Line(sb, "section linkset-child");
            Line(sb, "engine " + h.Engine.Name);
            Line(sb, "script " + scriptHash);
            WriteColourSaid(sb, said);
            WriteColourScene(sb, "root", root.RootPart);
            WriteColourScene(sb, "child", child);
        }

        return sb.ToString();
    }

    /// <summary>
    /// The two-prim linkset the two linkset sections run on, linked through
    /// the region's own path as the scale run's is, with the child resolved
    /// after the link (the same check, for the same reason: `OnRezScript`
    /// resolves the script's host through this very lookup, so a child the
    /// scene no longer resolves would rez into a null host and answer the null
    /// host's zeros).
    /// </summary>
    private static (SceneObjectGroup Root, SceneObjectPart Child) AddLinkedPair(SchedulerHarness h)
    {
        var root = SceneHelpers.AddSceneObject(h.Scene, "ColourRoot", Owner);
        var childGroup = SceneHelpers.AddSceneObject(h.Scene, "ColourChild", Owner);
        var child = childGroup.RootPart;
        root.LinkToGroup(childGroup);
        Require(h.Scene.GetSceneObjectPart(child.LocalId) != null,
            "the scene does not resolve the child part after linking");
        return (root, child);
    }

    /// <summary>
    /// One part's faces and side count after its run, as the scene holds them:
    /// each face's RGBA through the entry's own `GetFace`, which never answers
    /// null for an ordinary entry, and `GetNumberOfSides`. These are the reads
    /// the script cannot make of a part that is not its host.
    /// </summary>
    private static void WriteColourScene(StringBuilder sb, string what, SceneObjectPart part)
    {
        Primitive.TextureEntry tex = part.Shape.Textures;
        Require(tex != null, $"the {what} part has no texture entry to read");
        foreach (int face in ColourReadFaces)
        {
            Primitive.TextureEntryFace f = tex.GetFace((uint)face);
            Require(f != null, $"the {what} part has no face {face} to read");
            Color4 c = f.RGBA;
            Line(sb, what + "-face" + face + " after " + F(c.R) + " " + F(c.G) + " " + F(c.B) + " " + F(c.A));
        }
        Line(sb, what + "-sides after " + part.GetNumberOfSides());
    }

    /// <summary>One section's said lines, every one on channel 0, as hex.</summary>
    private static void WriteColourSaid(StringBuilder sb, List<(int Channel, string Message)> said)
    {
        foreach (var (channel, message) in said)
        {
            if (channel != 0)
                throw new InvalidOperationException("the colour script said on channel " + channel);
            Line(sb, "said " + channel + " " + Hex(Encoding.UTF8.GetBytes(message)));
        }
    }

    /// <summary>
    /// One section's run: rez the colour script into <paramref name="part"/>,
    /// pump until it said every case and waits, and return the lines. The run
    /// fails loudly unless the script settled on every case.
    /// </summary>
    private static List<(int Channel, string Message)> RunColourSection(
        SchedulerHarness h, SceneObjectPart part)
    {
        UUID item = h.RezScriptInto(part, ColourScript);
        var tap = new EventTap(h, item);
        if (!tap.PumpUntil(() => h.SaidOn.Count >= ColourCases.Length && h.RunStateOf(item) == "Waiting", Cap))
            throw new InvalidOperationException(
                "the colour script did not say every case: " + h.Diagnose(item)
                + h.StatusOf(item) + DiagnoseLoader(h.Loader, item));
        // A fixed window after it, so a line that comes later is recorded too.
        tap.PumpFor(TimeSpan.FromMilliseconds(500));
        if (h.RunStateOf(item) != "Waiting")
            throw new InvalidOperationException("the colour script is " + h.RunStateOf(item));
        if (h.SaidOn.Count != ColourCases.Length)
            throw new InvalidOperationException($"the colour run said {h.SaidOn.Count} lines, not {ColourCases.Length}");
        return h.SaidOn.ToList();
    }

    /// <summary>
    /// A harness for the colour sections: the chat throttle's config the said
    /// runs use and the ChatModule that records every llSay.
    /// </summary>
    private static SchedulerHarness ColourHarness(bool yengine)
    {
        var h = new SchedulerHarness(cfg => cfg.AddConfig("Chat"), withYEngine: yengine);
        RequireEngines(h, yengine);
        SceneHelpers.SetupSceneModules(h.Scene, h.Config, new ChatModule());
        return h;
    }
}