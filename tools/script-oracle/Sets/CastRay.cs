// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// cast-ray.txt: the Q471 llCastRay recording (the G8.8 cast-ray row), five
// sections on the pin's engine, one script and one case list each:
//
// - boxes: the full scene — the script's own static host prim, two further
//   static boxes, a physical box, a volume-detect box and a physical+phantom
//   box, all on one downward ray over flat terrain at 20 m — with the option
//   walk's answers: the default's nearest-other hit, the four data flags and
//   an unknown bit, the count and its clamp, the three reproducible reject
//   types against the nothing-to-hit and short-ray answers before the engine,
//   the phantom ask, the self-only ray the pin's own test names, the miss,
//   the zero count's shout and empty list, the odd list's past-the-end zero,
//   the float and text counts through the pin's conversions, the last-count-
//   wins walk and an unknown option pair.
// - linkset: a two-prim host linkset over a two-prim target linkset — the
//   asked count's ownPrims term (the pin's own ARayThatHitsOnlyTheScriptsOwn-
//   PrimOnTheWayStillGetsTheHitsAsked: own hits must not use up the count),
//   the self and same-linkset skips, the child's root key and link number,
//   and the root's LinkNum of 1 a two-part group carries (SceneObjectGroup.cs
//   2898-2916).
// - refused: the engine answers no hits, as the five-argument entry does when
//   a cast is refused (JoltScene.cs 2398-2404: "The 5-argument callers have
//   no way to be told, so they get no hits") — the body's empty-list answer
//   [0], which is what Ferroan's refused cast answers too.
// - agents: a presence hit and a consumer id no part and no presence
//   resolves — the pin's presence leg (ScenePresence's UUID as the key) and
//   its gone-part-gone-presence zero key (LSLSystemAPI.cs 17702-17710).
//   Ferroan casts no avatar body — the character plan has not landed — so
//   this section is the pin's evidence alone (docs/found/Q471.md).
// - exception: the engine throws, as the four-argument entry throws
//   RayCastTimeExceededException — the body's catch clears the results and
//   answers [RCERR_CAST_TIME_EXCEEDED], -3 (17734-17739). Ferroan's worker
//   refusal is not throwable from a test, so this section is the pin's
//   evidence alone; the frame's gone-owner answer beside the replay covers
//   Ferroan's -3.
//
// The stand-in is the pin's own test pattern (CastRayHitsTests.cs's
// FilteringScene) itself: it subclasses the BasicPhysics module's BasicScene —
// the concrete, inert physics scene the pin's own cast-ray filtering tests
// subclass — overrides SupportsRaycastWorldFiltered to the true the body reads
// (the value JoltScene.cs 2380 answers for the Jolt module), and overrides the
// five-argument RaycastWorld alone, the entry this body takes. JoltScene is
// sealed, so the stand-in cannot ride the Jolt class the ossl-info set uses;
// BasicScene is the pin's own seam for this exact question.
// Its scene is scripted: each box entry answers where the ray meets its
// axis-aligned box, computed by the stand-in's own slab arithmetic — the
// probe of the Ferroan side (a temporary crates/ferroan-physics scratch test,
// deleted before the commit) showed Jolt's box hits are exactly those face
// points for these shapes, so the two sides compute the same floats without
// either copying the other. The terrain entry is the one value no C#
// arithmetic can produce: Jolt's heightfield answers its hit at 20.0000095
// with a normal of (0, 5.96e-8, 1) and a depth of 31.9999905 for the flat
// 20 m map under this ray. The bits are the pin's own capture:
// fixtures/jolt-record/cast-ray-terrain.txt records this scene's terrain hit
// from the pin's JoltScene and the deterministic joltc (Q471's review fix),
// and crates/ferroan-physics/tests/cast_terrain_bits.rs replays that capture
// against Ferroan's native link and ties it to the constants below; the other
// Pin9 jolt-record fixtures' terrain hits (rez-ray.txt, ray-budgets.txt)
// carry the same normal off the same deterministic joltc commit this crate's
// native link carries. So the engine's bits have a pin-side capture while the
// body's handling of them is what this section records. Hits answer
// nearest-first up to the asked count, as Jolt's
// RayCastLimited does (probe: closest N in depth order), and the filter bits
// drop the kinds the cast rejects, mapped
// as JoltScene's ToQueryFilter maps them to layers and the probe confirmed
// per kind (a physical+phantom and a volume-detect box answer only the
// LSLPhantom ask; rejecting nonphysical drops the static boxes and the
// unresolvable id, rejecting physical drops the dynamic one, rejecting land
// drops the terrain).
//
// The answers are the script's own exact F and V text over the list's
// elements — Dump writes the length, then every element typed and valued
// (each key and string element as its llGetListEntryType number — the pin
// answers TYPE_KEY, 4, for the answer's item ids — the count suffix last) —
// one llSay line per case on channel 0, and the refused cast's DEBUG_CHANNEL
// shout as its own line. The `cast` lines are the engine's own account of the
// run: every five-argument call's asked count and answered hit count, in call
// order, which is where the asked formula min(256, count + ownPrims) and the
// never-asked answers are visible. The Rust compare in
// crates/ferroan-scene/src/frame/tests/cast_ray_replay.rs replays the boxes
// and linkset sections on the Ferroan frame through the region-start path
// over the same geometry — the boxes and its physical, phantom and
// volume-detect prims as stored parts (the physical ones at zero gravity
// modifier, so a stepped frame holds them at the placed pose) — and the said
// lines compare byte for byte. The agents, exception and refused sections
// have no Ferroan counterpart to replay: Ferroan casts no avatar body, a
// worker refusal is not throwable from a test, and no legitimate ini refuses
// a single cast deterministically (RayCastSimulatorBudgetMs answers values
// under its 0.1 ms floor with the default, and the budget counters reset on
// every heartbeat); the refused mapping rides the boxes section's miss ray
// through the same handler arm — the cleared hit list and the empty one are
// the same input — the ray-budget recording's zero-hits-kept refusal, and a
// cast_ray unit test. Their case lists say what they pin.

using OpenSim.Region.PhysicsModules.SharedBase;

namespace Ferroan.ScriptOracle;

internal static partial class Program
{
    private sealed class CastRaySet : RecordingSet
    {
        public override string Name => "cast-ray";

        public override string Record(string revision, bool yengine) => RunCastRay(revision, yengine);

        public override IEnumerable<(string Name, string Text)> Inputs =>
            new[]
            {
                ("cast-ray-boxes.lsl", CastRayScript(BoxesCases)),
                ("cast-ray-boxes-cases.txt", CasesText(BoxesCases)),
                ("cast-ray-linkset.lsl", CastRayScript(CastRayLinksetCases)),
                ("cast-ray-linkset-cases.txt", CasesText(CastRayLinksetCases)),
                ("cast-ray-refused.lsl", CastRayScript(RefusedCases)),
                ("cast-ray-refused-cases.txt", CasesText(RefusedCases)),
                ("cast-ray-agents.lsl", CastRayScript(AgentsCases)),
                ("cast-ray-agents-cases.txt", CasesText(AgentsCases)),
                ("cast-ray-exception.lsl", CastRayScript(ExceptionCases)),
                ("cast-ray-exception-cases.txt", CasesText(ExceptionCases)),
            };
    }

    // ── The recorded scene ───────────────────────────────────────────────────

    // The keys the replay places (cast_ray_replay.rs mirrors every one). The
    // stand-in's geometry is scripted beside them: the ray runs down through
    // (128, 128) from z 52 to z 20 over the flat terrain, and every box is a
    // 2 m cube centred on that line.
    private static readonly UUID HostId = new("00000000-0000-0000-0000-471000000001");
    private static readonly UUID TargetAId = new("00000000-0000-0000-0000-471000000002");
    private static readonly UUID TargetBId = new("00000000-0000-0000-0000-471000000003");
    private static readonly UUID PhysicalId = new("00000000-0000-0000-0000-471000000004");
    private static readonly UUID SensorId = new("00000000-0000-0000-0000-471000000005");
    private static readonly UUID PhantomId = new("00000000-0000-0000-0000-471000000006");
    private static readonly UUID LinkChildId = new("00000000-0000-0000-0000-471000000012");
    private static readonly UUID TargetRootId = new("00000000-0000-0000-0000-471000000021");
    private static readonly UUID TargetChildId = new("00000000-0000-0000-0000-471000000022");
    private static readonly UUID AgentId = new("00000000-0000-0000-0000-471000000031");

    /// <summary>A consumer id no part and no presence resolves — the pin's
    /// gone-part-gone-presence leg answers the zero key for it.</summary>
    private const uint UnresolvableId = 999999;

    // The terrain's hit bits for the flat 20 m map under this ray: the hit
    // point and the normal's odd y (TerrainHit derives the depth from them).
    // Jolt's heightfield arithmetic, not C#-computable; recorded from the
    // pin's own JoltScene in fixtures/jolt-record/cast-ray-terrain.txt, and
    // crates/ferroan-physics/tests/cast_terrain_bits.rs requires the capture
    // to carry these two bits and the depth they derive.
    private const uint TerrainZBits = 0x41A00005;
    private const uint TerrainNormalYBits = 0x33800001;

    private static float Bits(uint bits) => BitConverter.Int32BitsToSingle(unchecked((int)bits));

    // The ray's ends, as every case's expression spells them.
    private const string MainRay = "<128,128,52>, <128,128,20>";
    private const string SelfOnlyRay = "<128,128,47>, <128,128,44.5>";
    private const string MissRay = "<128,128,52>, <128,128,47>";
    private const string ShortRay = "<128,128,52>, <128,128,52.0005>";
    private const string LinksetSelfOnlyRay = "<128,128,49>, <128,128,46.2>";

    // ── The cases ────────────────────────────────────────────────────────────

    private static readonly (string Name, string Expr)[] BoxesCases =
    {
        // The default: one hit asked, the own prim skipped, the nearest other
        // prim answered — and the asked count's ownPrims term visible in the
        // cast line, since asking one would leave only the self hit and the
        // answer empty (the pin's own test's point).
        ("default_nearest_other", $"Dump(llCastRay({MainRay}, []))"),
        // The four data flags: the key, the link number (0 for a single-prim
        // group), the position, the normal, then the count.
        ("data_flags_seven", $"Dump(llCastRay({MainRay}, [2, 7]))"),
        ("data_flags_normal", $"Dump(llCastRay({MainRay}, [2, 1]))"),
        ("data_flags_linknum", $"Dump(llCastRay({MainRay}, [2, 4]))"),
        // An unknown data bit adds nothing: the same answer as the default.
        ("data_flags_unknown_bit", $"Dump(llCastRay({MainRay}, [2, 8]))"),
        // The count: two hits asked and answered, the terrain fourth.
        ("max_hits_two", $"Dump(llCastRay({MainRay}, [3, 2]))"),
        ("max_hits_four", $"Dump(llCastRay({MainRay}, [3, 4]))"),
        // Over the cap: clamped to 256, so the asked count is 256 and the
        // answer the scene's five hits less the self one.
        ("max_hits_three_hundred", $"Dump(llCastRay({MainRay}, [3, 300]))"),
        // The three reproducible rejects against the full scene: land drops
        // the terrain, nonphysical drops the static boxes, physical drops the
        // dynamic one. The phantom ask and the agent reject live in their own
        // cases and sections.
        ("reject_land", $"Dump(llCastRay({MainRay}, [0, 8, 3, 4]))"),
        ("reject_nonphysical", $"Dump(llCastRay({MainRay}, [0, 4, 3, 4]))"),
        ("reject_physical", $"Dump(llCastRay({MainRay}, [0, 2, 3, 4]))"),
        // The phantom ask: the volume-detect box nearest of all, the
        // physical+phantom box next, then the four the default answers.
        ("detect_phantom_all", $"Dump(llCastRay({MainRay}, [1, 1, 3, 8]))"),
        ("detect_phantom_nearest", $"Dump(llCastRay({MainRay}, [1, 7, 3, 1]))"),
        // The self-only ray: the one hit is the script's own prim, skipped, so
        // the answer is the empty count — the pin's own test's case.
        ("self_only_ray", $"Dump(llCastRay({SelfOnlyRay}, []))"),
        // The miss: nothing on the ray's way, the engine answers none.
        ("miss_ray", $"Dump(llCastRay({MissRay}, []))"),
        // The short ray: [0] before the engine is asked, no cast line.
        ("short_ray", $"Dump(llCastRay({ShortRay}, []))"),
        // The zero count: the shout on DEBUG_CHANNEL and the empty list, no
        // cast line.
        ("zero_count", $"Dump(llCastRay({MainRay}, [3, 0]))"),
        // The odd list: the lone RC_DETECT_PHANTOM reads its past-the-end
        // value as 0, so the phantom ask stays off and the count is 2.
        ("odd_options", $"Dump(llCastRay({MainRay}, [3, 2, 1]))"),
        // The float count truncates (FloatToInteger), the text count goes
        // through CastToInt, and a repeated option's last value wins.
        ("float_count", $"Dump(llCastRay({MainRay}, [3, 1.9]))"),
        ("text_count", $"Dump(llCastRay({MainRay}, [3, \"3\"]))"),
        ("last_count_wins", $"Dump(llCastRay({MainRay}, [3, 2, 3, 1]))"),
        // An unknown option's pair is skipped with it, so the count is 2.
        ("unknown_option_pair", $"Dump(llCastRay({MainRay}, [99, 5, 3, 2]))"),
    };

    private static readonly (string Name, string Expr)[] CastRayLinksetCases =
    {
        // The host is a two-prim linkset: the asked count adds both prims
        // (ownPrims), the child hit is skipped as the script's own linkset,
        // the root as the script's own part, and the target root answers.
        ("default_nearest_other", $"Dump(llCastRay({MainRay}, []))"),
        // The two-part group's root carries LinkNum 1 (SceneObjectGroup.cs
        // 2912-2915), so the link number element is 1, not the single-prim 0.
        ("root_key_linknum", $"Dump(llCastRay({MainRay}, [2, 6]))"),
        // Count two over the two-prim host: asked is min(256, count +
        // ownPrims), 2 + 2 at 17649-17651 — the recording's cast line carries
        // asked 4 answered 4, the own two hits take two of the four places,
        // and two survivors answer with the count saying 2.
        ("count_two_asks_four", $"Dump(llCastRay({MainRay}, [3, 2]))"),
        // The target child: the root key is its group's root, the link number
        // 2, and the terrain hit answers the zero key with a link number of 0
        // under the flag (the pin adds it for every hit).
        ("child_root_key_linknum", $"Dump(llCastRay({MainRay}, [2, 6, 3, 4]))"),
        ("reject_land_child", $"Dump(llCastRay({MainRay}, [0, 8, 3, 4]))"),
        // The self-only ray over the child: its hit is the script's own
        // linkset's, skipped, so the count is 0.
        ("self_only_ray", $"Dump(llCastRay({LinksetSelfOnlyRay}, []))"),
    };

    private static readonly (string Name, string Expr)[] RefusedCases =
    {
        // Every cast in this section is refused: the engine answers no hits,
        // and the body's answer is the empty count [0] — what Ferroan's
        // refused cast answers too.
        ("default_refused", $"Dump(llCastRay({MainRay}, []))"),
        ("flags_refused", $"Dump(llCastRay({MainRay}, [2, 7, 3, 2]))"),
        ("phantom_refused", $"Dump(llCastRay({MainRay}, [1, 1, 3, 8]))"),
    };

    private static readonly (string Name, string Expr)[] AgentsCases =
    {
        // The presence's hit answers the presence's UUID as the key, and the
        // unresolvable id answers the zero key — the pin's gone-part-gone-
        // presence leg. Ferroan casts no avatar body, so this section has no
        // replay counterpart (docs/found/Q471.md).
        ("all_types_count_eight", $"Dump(llCastRay({MainRay}, [3, 8]))"),
        // The agent reject drops the presence's hit and keeps the rest.
        ("reject_agents", $"Dump(llCastRay({MainRay}, [0, 1, 3, 8]))"),
        // Rejecting the nonphysical drops the static boxes and the
        // unresolvable id with them; the physical, the agent and the terrain
        // answer.
        ("reject_nonphysical", $"Dump(llCastRay({MainRay}, [0, 4, 3, 8]))"),
    };

    private static readonly (string Name, string Expr)[] ExceptionCases =
    {
        // The engine throws: the catch clears the results and answers
        // RCERR_CAST_TIME_EXCEEDED, -3. Ferroan's worker refusal is not
        // throwable from a test; the frame's gone-owner answer beside the
        // replay covers Ferroan's -3.
        ("default_thrown", $"Dump(llCastRay({MainRay}, []))"),
        ("flags_thrown", $"Dump(llCastRay({MainRay}, [2, 7, 3, 2]))"),
    };

    // ── The scripts ──────────────────────────────────────────────────────────

    // Dump writes the answer's whole shape: the length, then every element
    // typed and valued — each key and string element as the llGetListEntryType
    // number the engine answered for it and its text, the integers and the
    // count as numbers, the vectors as the exact F/V text — so an element in
    // the wrong place, a wrong key, a count that disagrees with the hits and a
    // normal that reads differently all fail the compare. The number is the
    // element's type, not a shared prefix: the body adds the item id's text
    // (17718, `results.Add(itemID.ToString())`) and the pin's
    // llGetListEntryType answers TYPE_KEY (4) for it, a string its UUID parse
    // accepts (16126-16129), so the recorded lines carry 4 where a string
    // element would carry 3 — the first-pass review's check 4, which a shared
    // " k:" prefix for both types could not tell apart.
    private const string DumpFunc =
        "string Dump(list L)\n{\n"
        + "    integer n = llGetListLength(L);\n"
        + "    string s = (string)n;\n"
        + "    integer i = 0;\n"
        + "    while (i < n)\n    {\n"
        + "        integer t = llGetListEntryType(L, i);\n"
        + "        if (t == TYPE_KEY || t == TYPE_STRING) s = s + \" \" + (string)t + \":\" + (string)llList2String(L, i);\n"
        + "        else if (t == TYPE_INTEGER) s = s + \" i:\" + (string)llList2Integer(L, i);\n"
        + "        else if (t == TYPE_FLOAT) s = s + \" f:\" + F(llList2Float(L, i));\n"
        + "        else if (t == TYPE_VECTOR) s = s + \" v:\" + V(llList2Vector(L, i));\n"
        + "        else s = s + \" t:\" + (string)t;\n"
        + "        i = i + 1;\n    }\n"
        + "    return s;\n}\n\n";

    /// <summary>One section's script: the exact-text functions, Dump, then one
    /// llSay line per case in list order.</summary>
    private static string CastRayScript((string Name, string Expr)[] cases)
    {
        var sb = new StringBuilder(ExactText);
        sb.Append(DumpFunc);
        sb.Append("default\n{\n    state_entry()\n    {\n");
        foreach (var (name, expr) in cases)
        {
            sb.Append("        llSay(0, \"").Append(name).Append(" \" + ").Append(expr).Append(");\n");
        }
        sb.Append("    }\n}\n");
        return sb.ToString();
    }

    // ── The stand-in ─────────────────────────────────────────────────────────

    /// <summary>What an entry is, for the filter bit that answers it: the
    /// static and unresolvable kinds answer the nonphysical bit, the physical
    /// the physical one, the phantom and the volume-detect box the LSLPhantom
    /// ask alone (Jolt's layers put both on the sensor layer whatever their
    /// physics flag, as the probe confirmed), the terrain the land bit and the
    /// agent the agent bit — JoltScene's ToQueryFilter's mapping, read per
    /// kind.</summary>
    private enum CastRayKind
    {
        Static,
        Physical,
        Phantom,
        Sensor,
        Terrain,
        Agent,
        Bogus,
    }

    /// <summary>One scripted scene entry: a box at its centre with a half
    /// extent and the part whose LocalId is the hit's consumer id, or the
    /// terrain, or the fixed unresolvable id.</summary>
    private sealed class CastRayEntry
    {
        public CastRayKind Kind;
        public Vector3 Center;
        public float Half = 1f;
        public uint FixedId;
        public Func<SceneObjectPart> Part;
        public Func<ScenePresence> Presence;

        public uint Id() => Part is not null
            ? Part().LocalId
            : Presence is not null
                ? Presence().LocalId
                : FixedId;
    }

    /// <summary>The recorded engine: the pin's own test seam — the
    /// BasicPhysics module's BasicScene, which the pin's cast-ray filtering
    /// test subclasses — with the filtered support overridden to the true the
    /// body reads and the five-argument entry overridden to answer the
    /// scripted scene. The boxes are the stand-in's own slab arithmetic —
    /// exact for these shapes, as the Ferroan-side probe showed Jolt's hits
    /// are — the terrain carries the committed test's bits and the rest is
    /// scripted; the hits answer nearest-first up to the asked count, as
    /// RayCastLimited does. The
    /// refuse mode answers no hits, as the refused five-argument cast does;
    /// the throw mode throws, as the four-argument entry's exception does.</summary>
    private sealed class CastRayStandIn : OpenSim.Region.PhysicsModules.BasicPhysics.BasicScene
    {
        public readonly List<CastRayEntry> Entries = new();
        public readonly List<string> Casts = new();
        public bool Refuse;
        public bool Throw;

        public override bool SupportsRaycastWorldFiltered() => true;

        public override object RaycastWorld(Vector3 position, Vector3 direction, float length, int Count, RayFilterFlags filter)
        {
            if (Throw)
            {
                Casts.Add($"asked {Count} threw");
                throw new InvalidOperationException("the stand-in engine threw");
            }
            if (Refuse)
            {
                Casts.Add($"asked {Count} answered 0");
                return new List<ContactResult>();
            }
            var hits = new List<ContactResult>();
            foreach (CastRayEntry entry in Entries)
            {
                if (!Allowed(entry.Kind, filter)) continue;
                ContactResult? hit = entry.Kind == CastRayKind.Terrain
                    ? TerrainHit(position, direction, length)
                    : BoxHit(entry, position, direction, length);
                if (hit is { } result) hits.Add(result);
            }
            hits.Sort((a, b) => a.Depth.CompareTo(b.Depth));
            if (hits.Count > Count) hits.RemoveRange(Count, hits.Count - Count);
            Casts.Add($"asked {Count} answered {hits.Count}");
            return hits;
        }

        private static bool Allowed(CastRayKind kind, RayFilterFlags filter) => kind switch
        {
            CastRayKind.Static => (filter & RayFilterFlags.nonphysical) != 0,
            CastRayKind.Bogus => (filter & RayFilterFlags.nonphysical) != 0,
            CastRayKind.Physical => (filter & RayFilterFlags.physical) != 0,
            CastRayKind.Phantom => (filter & RayFilterFlags.LSLPhantom) != 0,
            CastRayKind.Sensor => (filter & RayFilterFlags.LSLPhantom) != 0,
            CastRayKind.Terrain => (filter & RayFilterFlags.land) != 0,
            CastRayKind.Agent => (filter & RayFilterFlags.agent) != 0,
            _ => false,
        };

        /// <summary>The axis component of a vector: the OpenMetaverse Vector3
        /// carries X, Y and Z and no indexer, and the slab loop reads its axes
        /// by number.</summary>
        private static float Comp(Vector3 v, int axis) => axis switch
        {
            0 => v.X,
            1 => v.Y,
            _ => v.Z,
        };

        /// <summary>The slab intersection of the ray with one axis-aligned
        /// box: the entry face's point as the position, the face's normal, and
        /// the entry distance as the depth, all from the caller's start. A ray
        /// that starts inside answers nothing — the body always sets
        /// BackFaceCull, and the exit face is a back face.</summary>
        private static ContactResult? BoxHit(CastRayEntry entry, Vector3 position, Vector3 direction, float length)
        {
            float tMin = 0f;
            float tMax = length;
            int face = -1;
            float sign = 1f;
            for (int axis = 0; axis < 3; axis++)
            {
                float lo = Comp(entry.Center, axis) - entry.Half;
                float hi = Comp(entry.Center, axis) + entry.Half;
                float d = Comp(direction, axis);
                if (MathF.Abs(d) < 1e-9f)
                {
                    float p = Comp(position, axis);
                    if (p < lo || p > hi) return null;
                    continue;
                }
                float t1 = (lo - Comp(position, axis)) / d;
                float t2 = (hi - Comp(position, axis)) / d;
                if (t1 > t2) (t1, t2) = (t2, t1);
                if (t1 > tMin)
                {
                    tMin = t1;
                    face = axis;
                    sign = d < 0f ? 1f : -1f;
                }
                if (t2 < tMax) tMax = t2;
                if (tMin > tMax) return null;
            }
            if (face < 0 || tMin > length) return null;
            var normal = Vector3.Zero;
            if (face == 0) normal.X = sign;
            else if (face == 1) normal.Y = sign;
            else normal.Z = sign;
            return new ContactResult
            {
                ConsumerID = entry.Id(),
                Pos = position + direction * tMin,
                Normal = normal,
                Depth = tMin,
            };
        }

        /// <summary>The terrain's captured bits: the hit at the captured point
        /// above the flat map, the captured normal, and the depth derived from
        /// them — start minus the hit point, which for this vertical ray is
        /// the captured depth exactly. The plane crossing decides whether the
        /// ray reaches it at all.</summary>
        private static ContactResult? TerrainHit(Vector3 position, Vector3 direction, float length)
        {
            if (direction.Z >= 0f) return null;
            float depth = position.Z - Bits(TerrainZBits);
            if (depth < 0f || depth > length) return null;
            return new ContactResult
            {
                ConsumerID = 0,
                Pos = position + direction * depth,
                Normal = new Vector3(0f, Bits(TerrainNormalYBits), 1f),
                Depth = depth,
            };
        }
    }

    // ── The run ──────────────────────────────────────────────────────────────

    /// <summary>The five sections, one harness each: the boxes scene with the
    /// full option walk, the linkset scene, the refused engine, the agents
    /// scene with the presence and the unresolvable id, and the throwing
    /// engine.</summary>
    private static string RunCastRay(string revision, bool yengine)
    {
        var sb = new StringBuilder();
        Line(sb, "pin " + revision);

        RunSection(sb, yengine, "boxes", BoxesCases, (h, standIn) =>
        {
            var host = AddCastPart(h, HostId, new Vector3(128f, 128f, 45f));
            var a = AddCastPart(h, TargetAId, new Vector3(128f, 128f, 40f));
            var b = AddCastPart(h, TargetBId, new Vector3(128f, 128f, 35f));
            var physical = AddCastPart(h, PhysicalId, new Vector3(128f, 128f, 30f));
            var sensor = AddCastPart(h, SensorId, new Vector3(128f, 128f, 48f));
            var phantom = AddCastPart(h, PhantomId, new Vector3(128f, 128f, 42.5f));
            Box(standIn, CastRayKind.Static, host, new Vector3(128f, 128f, 45f));
            Box(standIn, CastRayKind.Static, a, new Vector3(128f, 128f, 40f));
            Box(standIn, CastRayKind.Static, b, new Vector3(128f, 128f, 35f));
            Box(standIn, CastRayKind.Physical, physical, new Vector3(128f, 128f, 30f));
            Box(standIn, CastRayKind.Sensor, sensor, new Vector3(128f, 128f, 48f));
            Box(standIn, CastRayKind.Phantom, phantom, new Vector3(128f, 128f, 42.5f));
            Terrain(standIn);
            return host;
        });

        RunSection(sb, yengine, "linkset", CastRayLinksetCases, (h, standIn) =>
        {
            var (host, child) = AddCastLinkset(h, HostId, LinkChildId);
            var (root, grandChild) = AddCastLinkset(h, TargetRootId, TargetChildId);
            // The host's own child first: the ray meets it before the host's
            // root, so the ownPrims buffer and both skips ride on it.
            Box(standIn, CastRayKind.Static, child, new Vector3(128f, 128f, 47.5f));
            Box(standIn, CastRayKind.Static, host, new Vector3(128f, 128f, 45f));
            Box(standIn, CastRayKind.Static, root, new Vector3(128f, 128f, 40f));
            Box(standIn, CastRayKind.Static, grandChild, new Vector3(128f, 128f, 37f));
            Terrain(standIn);
            return host;
        });

        RunSection(sb, yengine, "refused", RefusedCases, (h, standIn) =>
        {
            standIn.Refuse = true;
            var host = AddCastPart(h, HostId, new Vector3(128f, 128f, 45f));
            var a = AddCastPart(h, TargetAId, new Vector3(128f, 128f, 40f));
            Box(standIn, CastRayKind.Static, host, new Vector3(128f, 128f, 45f));
            Box(standIn, CastRayKind.Static, a, new Vector3(128f, 128f, 40f));
            Terrain(standIn);
            return host;
        });

        RunSection(sb, yengine, "agents", AgentsCases, (h, standIn) =>
        {
            var host = AddCastPart(h, HostId, new Vector3(128f, 128f, 45f));
            var a = AddCastPart(h, TargetAId, new Vector3(128f, 128f, 40f));
            var b = AddCastPart(h, TargetBId, new Vector3(128f, 128f, 35f));
            var physical = AddCastPart(h, PhysicalId, new Vector3(128f, 128f, 30f));
            var agent = SceneHelpers.AddScenePresence(h.Scene, AgentId);
            Box(standIn, CastRayKind.Static, host, new Vector3(128f, 128f, 45f));
            Box(standIn, CastRayKind.Static, a, new Vector3(128f, 128f, 40f));
            Box(standIn, CastRayKind.Static, b, new Vector3(128f, 128f, 35f));
            Box(standIn, CastRayKind.Physical, physical, new Vector3(128f, 128f, 30f));
            standIn.Entries.Add(new CastRayEntry
            {
                Kind = CastRayKind.Bogus,
                Center = new Vector3(128f, 128f, 27.5f),
                FixedId = UnresolvableId,
            });
            standIn.Entries.Add(new CastRayEntry
            {
                Kind = CastRayKind.Agent,
                Center = new Vector3(128f, 128f, 25f),
                Presence = () => agent,
            });
            Terrain(standIn);
            return host;
        });

        RunSection(sb, yengine, "exception", ExceptionCases, (h, standIn) =>
        {
            standIn.Throw = true;
            var host = AddCastPart(h, HostId, new Vector3(128f, 128f, 45f));
            var a = AddCastPart(h, TargetAId, new Vector3(128f, 128f, 40f));
            Box(standIn, CastRayKind.Static, host, new Vector3(128f, 128f, 45f));
            Box(standIn, CastRayKind.Static, a, new Vector3(128f, 128f, 40f));
            Terrain(standIn);
            return host;
        });

        return sb.ToString();
    }

    /// <summary>One section: the harness with the chat module, the stand-in
    /// attached before the parts (the faithful order), the setup's scene, the
    /// script rezzed into the part the setup returns, and the run's lines —
    /// the engine, the script's hash, every cast the engine saw, every said
    /// line and the refused cast's shout in their true order, and the queue.
    /// The run fails loudly unless the script settled on every line.</summary>
    private static void RunSection(
        StringBuilder sb,
        bool yengine,
        string name,
        (string Name, string Expr)[] cases,
        Func<SchedulerHarness, CastRayStandIn, SceneObjectPart> setup)
    {
        using var h = new SchedulerHarness(cfg => cfg.AddConfig("Chat"), withYEngine: yengine);
        RequireEngines(h, yengine);
        SceneHelpers.SetupSceneModules(h.Scene, h.Config, new ChatModule());
        var standIn = new CastRayStandIn();
        h.Scene.PhysicsScene = standIn;
        SceneObjectPart host = setup(h, standIn);

        string script = CastRayScript(cases);
        UUID item = h.RezScriptInto(host, script);
        // Every case says one line, and the boxes section's zero count also
        // shouts on DEBUG_CHANNEL.
        int expected = cases.Length + (name == "boxes" ? 1 : 0);
        var tap = new EventTap(h, item);
        if (!tap.PumpUntil(() => h.SaidOn.Count >= expected && h.RunStateOf(item) == "Waiting", Cap))
            throw new InvalidOperationException($"the {name} script did not say every case: " + h.Diagnose(item));
        tap.PumpFor(TimeSpan.FromMilliseconds(500));
        if (h.RunStateOf(item) != "Waiting")
            throw new InvalidOperationException($"the {name} script is " + h.RunStateOf(item));
        if (h.SaidOn.Count != expected)
            throw new InvalidOperationException($"the {name} run said {h.SaidOn.Count} lines, not {expected}");

        Line(sb, "section " + name);
        Line(sb, "engine " + h.Engine.Name);
        Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(script))));
        foreach (string cast in standIn.Casts) Line(sb, "cast " + cast);
        foreach (var (channel, message) in h.SaidOn)
        {
            if (channel == 0) Line(sb, "said 0 " + Hex(Encoding.UTF8.GetBytes(message)));
            else if (channel == DebugChannel) Line(sb, "shout " + Hex(Encoding.UTF8.GetBytes(message)));
            else throw new InvalidOperationException($"the {name} script said on channel {channel}");
        }
        Line(sb, "queue " + tap.Queue().Count);
    }

    /// <summary>A single-prim part at the scene position, the ground set's
    /// placement, added after the stand-in so no actor is asked of it.</summary>
    private static SceneObjectPart AddCastPart(SchedulerHarness h, UUID uuid, Vector3 at)
    {
        var part = new SceneObjectPart(Owner, PrimitiveBaseShape.Default, Vector3.Zero, Quaternion.Identity, Vector3.Zero)
        {
            Name = PrimName,
            UUID = uuid,
        };
        var group = new SceneObjectGroup(part);
        h.Scene.AddNewSceneObject(group, false);
        group.AbsolutePosition = at;
        return part;
    }

    /// <summary>A two-prim linkset: the child added before the scene sees the
    /// group, so AttachToScene gives both parts their local ids and the child
    /// its LinkNum of 2 with the root's 1 (SceneObjectGroup.cs 2907-2916).</summary>
    private static (SceneObjectPart Root, SceneObjectPart Child) AddCastLinkset(SchedulerHarness h, UUID rootUuid, UUID childUuid)
    {
        var root = new SceneObjectPart(Owner, PrimitiveBaseShape.Default, Vector3.Zero, Quaternion.Identity, Vector3.Zero)
        {
            Name = PrimName,
            UUID = rootUuid,
        };
        var child = new SceneObjectPart(Owner, PrimitiveBaseShape.Default, Vector3.Zero, Quaternion.Identity, Vector3.Zero)
        {
            Name = PrimName,
            UUID = childUuid,
        };
        var group = new SceneObjectGroup(root);
        group.AddPart(child);
        h.Scene.AddNewSceneObject(group, false);
        return (root, child);
    }

    private static void Box(CastRayStandIn standIn, CastRayKind kind, SceneObjectPart part, Vector3 center) =>
        standIn.Entries.Add(new CastRayEntry { Kind = kind, Center = center, Part = () => part });

    private static void Terrain(CastRayStandIn standIn) =>
        standIn.Entries.Add(new CastRayEntry { Kind = CastRayKind.Terrain, Center = new Vector3(128f, 128f, 20f) });
}