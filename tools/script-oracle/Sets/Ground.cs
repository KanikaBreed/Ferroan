// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// ground.txt: Q457's llGround, llWater, llGroundSlope, llGroundNormal and
// llGroundContour recording (the G7.5 Ground and water row's five feasible
// functions; llEdgeOfWorld moved to row Q457b, which needs the region
// identity and a grid-service path no row lands), two sections on two
// terrain states, one script:
//
// - terrain: the heightmap filled cell by cell — the recipe the pin's own
//   tests use (TerrainWindMediaBoxTests.Ground) — with
//   0.5x + 0.25y + 0.0625·((x²+y²) mod 16), a slope with curvature on both
//   axes and no two neighbouring corners equal, so the NW and SE triangles
//   of a cell answer different normals there; water height 30.0, a plain
//   assignment to RegionSettings.WaterHeight as ZephyrWindSnapshotTests
//   does, so the read is not the 20.0 default; and the prim at
//   (100.25, 100.75), whose fractional parts put the center case on the NW
//   triangle of its cell and the +0.5 x-offset exactly on the triangle's
//   diagonal boundary. The cases walk the interior (both of GetHeight's
//   interpolation branches, both triangle selections and the strict
//   boundary between them), past each of the four edges and both far
//   corners, where llGround's unclamped sample reaches GetHeight's edge
//   arms and the slope family's GroundPoint clamp reads the edge cell's
//   triangle — the asymmetry the row asks for — then the two derived
//   vectors at the center and at the east edge, where the zero-delta arm's
//   signed zeros show, and three water offsets that all answer the one
//   height, because the pin's llWater never reads its offset.
// - flat: the same script on a 21.0 heightmap — the pin's
//   FlatGroundHasNoSlopeAnUpNormalAndNoContour state — with water 45.5 and
//   the prim at (200.5, 30.25). Every ground case answers +21, every slope
//   <+0,+0,-0>, every normal <+0,+0,+1> and every contour <-0,+0,+0>: the
//   signed zeros NormalToSlope's 0.0/-1.0 division and the contour's
//   -slope.Y make, which the pin's own distance compares cannot see and
//   the exact text carries.
//
// The answers are the script's own exact F and V text (the pin's float
// spelling: sign, 24-bit significand, power of two, the zero's sign read
// with llAtan2), one llSay line per case on channel 0. ground.lsl is the
// script, ground-cases.txt the name and expression of every case. The Rust
// compare in crates/ferroan-scene/src/frame/tests/ground_replay.rs replays
// both sections on the Ferroan frame through the region-start path — the
// entry the production region start runs — over the same heightmap cells,
// the same water heights and the same prim positions.
//
// The sections run rezz into the placed part (TaskInventoryHelpers.AddScript
// plus the engine's OnRezScript through reflection, the harness's
// RezScriptInto), which is the rez entry; the answers are the engine's and
// the terrain's. The pin's own tests of these very functions are
// TerrainWindMediaBoxTests.Ground/At (the fill and the placement),
// FlatGroundHasNoSlopeAnUpNormalAndNoContour (85-92),
// AOneInOneSlopeGivesHalcyonsVectors (95-105) and
// AnOffsetOffTheRegionReadsTheEdgeCell (110-115). A NaN offset is no case:
// GroundPoint's Math.Clamp passes it through and the pin's (int) cast is
// undefined there, so no answer exists to record (docs/found/Q457.md).

namespace Ferroan.ScriptOracle;

internal static partial class Program
{
    private sealed class GroundSet : RecordingSet
    {
        public override string Name => "ground";

        public override string Record(string revision, bool yengine) => RunGround(revision, yengine);

        public override IEnumerable<(string Name, string Text)> Inputs =>
            new[] { ("ground.lsl", GroundScript), ("ground-cases.txt", CasesText(GroundCases)) };
    }

    // ── The ground cases (Q457, the G7.5 row) ─────────────────────────────────

    private static readonly (string Name, string Expr)[] GroundCases =
    {
        // llGround: the interior on both interpolation branches (the center
        // case sits at dx 0.25, dy 0.75 — the dy > dx split — and the two
        // offset cases separate the branches by more than any rounding can),
        // then past each edge and both far corners, where the edge arms
        // answer the edge column, row or cell.
        ("ground_center", "F(llGround(<0.0,0.0,0.0>))"),
        ("ground_dy_gt_dx", "F(llGround(<0.0,0.8,0.0>))"),
        ("ground_dx_gt_dy", "F(llGround(<0.6,-0.4,0.0>))"),
        ("ground_negative_offset", "F(llGround(<-0.625,0.375,0.0>))"),
        ("ground_west_edge", "F(llGround(<-200.0,0.0,0.0>))"),
        ("ground_east_edge", "F(llGround(<200.0,0.0,0.0>))"),
        ("ground_south_edge", "F(llGround(<0.0,-200.0,0.0>))"),
        ("ground_north_edge", "F(llGround(<0.0,200.0,0.0>))"),
        ("ground_corner_sw", "F(llGround(<-150.0,-150.0,0.0>))"),
        ("ground_corner_ne", "F(llGround(<200.0,200.0,0.0>))"),
        // The slope family: the center cell's NW triangle, the exact diagonal
        // boundary (which takes the SE triangle, the comparison being
        // strict), SE beside it, then past each edge, where GroundPoint's
        // clamp holds the point on the map and the edge cell's triangle or
        // zero-delta arm answers.
        ("slope_center_nw", "V(llGroundSlope(<0.0,0.0,0.0>))"),
        ("slope_diagonal_boundary", "V(llGroundSlope(<0.5,0.0,0.0>))"),
        ("slope_se", "V(llGroundSlope(<0.6,0.0,0.0>))"),
        ("slope_west_edge", "V(llGroundSlope(<-200.0,0.0,0.0>))"),
        ("slope_east_edge", "V(llGroundSlope(<200.0,0.0,0.0>))"),
        ("slope_south_edge", "V(llGroundSlope(<0.0,-200.0,0.0>))"),
        ("slope_north_edge", "V(llGroundSlope(<0.0,200.0,0.0>))"),
        // The two derived vectors at the center and at the east edge, where
        // the zero-delta arm's signed zeros show in the text.
        ("normal_center", "V(llGroundNormal(<0.0,0.0,0.0>))"),
        ("normal_east_edge", "V(llGroundNormal(<200.0,0.0,0.0>))"),
        ("contour_center", "V(llGroundContour(<0.0,0.0,0.0>))"),
        ("contour_east_edge", "V(llGroundContour(<200.0,0.0,0.0>))"),
        // llWater: three offsets, one answer per section — the pin never
        // reads the offset, and the section's water height is not the
        // 20.0 default, so a handler that read the ground, the offset or
        // the default answers different text here.
        ("water_center", "F(llWater(<0.0,0.0,0.0>))"),
        ("water_far_offset", "F(llWater(<123.5,-45.25,0.0>))"),
        ("water_off_region", "F(llWater(<-500.0,500.0,0.0>))"),
    };

    // The script: the exact-text functions, then one llSay line per case in
    // list order, as the scale and vector cases are built.
    private static string GroundScript
    {
        get
        {
            var sb = new StringBuilder(ExactText);
            sb.Append("default\n{\n    state_entry()\n    {\n");
            foreach (var (name, expr) in GroundCases)
            {
                sb.Append("        llSay(0, \"").Append(name).Append(" \" + ").Append(expr).Append(");\n");
            }
            sb.Append("    }\n}\n");
            return sb.ToString();
        }
    }

    // The terrain fill: a slope with curvature on both axes. Every term is
    // an exact multiple of 1/16 below 2^8, so every cell height is exact in
    // a float on both sides, and the modulo term keeps no two neighbouring
    // corners equal, so the cell's two triangles answer different normals.
    private static float TerrainHeight(int x, int y)
        => 0.5f * x + 0.25f * y + 0.0625f * ((x * x + y * y) % 16);

    // The fill, the pin's own recipe (TerrainWindMediaBoxTests.Ground).
    private static void FillTerrain(Scene scene, Func<int, int, float> height)
    {
        var map = scene.Heightmap;
        for (int x = 0; x < map.Width; x++)
            for (int y = 0; y < map.Height; y++)
                map[x, y] = height(x, y);
    }

    // ── The run ───────────────────────────────────────────────────────────────

    /// <summary>
    /// The two sections, one harness each: the filled heightmap with the
    /// non-default water and the prim at (100.25, 100.75), and the flat
    /// heightmap with the other water and the other prim position. Every
    /// section is the same script on a different terrain state, so the
    /// sections' answers tell the two states apart by name.
    /// </summary>
    private static string RunGround(string revision, bool yengine)
    {
        var sb = new StringBuilder();
        Line(sb, "pin " + revision);
        string scriptHash = Hex(SHA256.HashData(Encoding.UTF8.GetBytes(GroundScript)));

        // ── terrain: the filled map, water 30.0, the prim on the slope ──
        using (var h = GroundHarness(yengine))
        {
            FillTerrain(h.Scene, TerrainHeight);
            h.Scene.RegionInfo.RegionSettings.WaterHeight = 30.0;
            var part = GroundPrim(h, new Vector3(100.25f, 100.75f, 20.0f));
            var run = RunGroundSection(h, part);
            Line(sb, "section terrain");
            Line(sb, "engine " + h.Engine.Name);
            Line(sb, "script " + scriptHash);
            WriteGroundSaid(sb, run.Said);
            Line(sb, "queue " + run.Queue);
        }

        // ── flat: the pin's flat-ground state, water 45.5, the other prim ──
        using (var h = GroundHarness(yengine))
        {
            FillTerrain(h.Scene, (_, _) => 21.0f);
            h.Scene.RegionInfo.RegionSettings.WaterHeight = 45.5;
            var part = GroundPrim(h, new Vector3(200.5f, 30.25f, 20.0f));
            var run = RunGroundSection(h, part);
            Line(sb, "section flat");
            Line(sb, "engine " + h.Engine.Name);
            Line(sb, "script " + scriptHash);
            WriteGroundSaid(sb, run.Said);
            Line(sb, "queue " + run.Queue);
        }

        return sb.ToString();
    }

    /// <summary>
    /// A harness for the ground sections: the chat throttle's config the
    /// said runs use and the ChatModule that records every llSay.
    /// </summary>
    private static SchedulerHarness GroundHarness(bool yengine)
    {
        var h = new SchedulerHarness(cfg => cfg.AddConfig("Chat"), withYEngine: yengine);
        RequireEngines(h, yengine);
        SceneHelpers.SetupSceneModules(h.Scene, h.Config, new ChatModule());
        return h;
    }

    /// <summary>A prim at <paramref name="at"/>, placed the way the scale
    /// sections place theirs.</summary>
    private static SceneObjectPart GroundPrim(SchedulerHarness h, Vector3 at)
    {
        var part = new SceneObjectPart(Owner, PrimitiveBaseShape.Default, Vector3.Zero, Quaternion.Identity, Vector3.Zero)
        {
            Name = PrimName,
            UUID = Source,
        };
        var group = new SceneObjectGroup(part);
        h.Scene.AddNewSceneObject(group, false);
        group.AbsolutePosition = at;
        return part;
    }

    /// <summary>
    /// One section's run: rez the ground script into <paramref name="part"/>,
    /// pump until it said every case and waits, and record the lines and the
    /// queue. The run fails loudly unless the script settled on every case.
    /// </summary>
    private static (List<(int Channel, string Message)> Said, int Queue) RunGroundSection(
        SchedulerHarness h, SceneObjectPart part)
    {
        UUID item = h.RezScriptInto(part, GroundScript);
        var tap = new EventTap(h, item);
        if (!tap.PumpUntil(() => h.SaidOn.Count >= GroundCases.Length && h.RunStateOf(item) == "Waiting", Cap))
            throw new InvalidOperationException("the ground script did not say every case: " + h.Diagnose(item));
        // A fixed window after it, so a line that comes later is recorded too.
        tap.PumpFor(TimeSpan.FromMilliseconds(500));
        if (h.RunStateOf(item) != "Waiting")
            throw new InvalidOperationException("the ground script is " + h.RunStateOf(item));
        if (h.SaidOn.Count != GroundCases.Length)
            throw new InvalidOperationException($"the ground run said {h.SaidOn.Count} lines, not {GroundCases.Length}");
        return (h.SaidOn.ToList(), tap.Queue().Count);
    }

    /// <summary>One section's said lines, every one on channel 0, as hex.</summary>
    private static void WriteGroundSaid(StringBuilder sb, List<(int Channel, string Message)> said)
    {
        foreach (var (channel, message) in said)
        {
            if (channel != 0)
                throw new InvalidOperationException("the ground script said on channel " + channel);
            Line(sb, "said " + channel + " " + Hex(Encoding.UTF8.GetBytes(message)));
        }
    }
}