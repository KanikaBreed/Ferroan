// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// gltf.txt: Q505's eight render-material and GLTF-override functions —
// llGetRenderMaterial, llSetRenderMaterial, llIsLinkGLTFMaterial,
// llSetLinkGLTFOverrides, llRenderMaterial, llGetMaterialOverride,
// llSetLinkRenderMaterial and llGetLinkGLTFOverrides — recorded on the pin's
// Phlox engine (LSLSystemAPI.cs 19764-19858, 20117-20120, 21383-21401,
// 21753-21763, 22356-22407 and GltfMaterialOverride.cs, Pin10 7dbaf74dd6),
// four sections:
//
// - root: a solo prim carrying the material item "Q505Mat" (asset
//   00000000-0000-0000-0000-0000505000a1) at the default full permissions.
//   The script reads and writes through the five functions the pinned SLua
//   engine declares: the initial NULL_KEY reads, an out-of-range face, a set
//   by inventory name and the read that answers the name back, the ALL_SIDES
//   read of face zero, a set by key (the second material,
//   00000000-0000-0000-0000-0000505000a2, is not in the inventory, so the
//   full-perm object shows its key), the ALL_SIDES set, the face-specific
//   NULL_KEY clear with the other faces untouched, the restore, the
//   llIsLinkGLTFMaterial reads (LINK_THIS per face and ALL_SIDES, the
//   unconditional zero for a link naming several prims, the out-of-range
//   face), the three override writes — ALL_SIDES, one face, and the face
//   whose base colour reads as unset — then a face-3 material clear and an
//   override write to that material-less face, then a same-material rewrite
//   of face four and an unset write to it, all as statements, because the
//   pinned engine declares the function void (builtins.txt) even though
//   Phlox's body answers whether a face changed. The unset-base-colour write
//   pins what an unset leaves: the face's stored alpha, so the codec's
//   own default colour comes back in the data; the face-3 write pins the
//   edit's rule that a face without a material stores nothing; and the
//   face-four pair pins that a material write takes the face's overrides with
//   it — the rewrite leaves the entry untouched and clears the override, and
//   the unset write after it stores nothing, where an override that survived
//   the rewrite would seed the edit and come back as the codec's default
//   colour over its surviving alpha. The
//   recording's state lines carry the part's final render-material entries
//   and stored override data, hex-encoded: the override data is the pin's own
//   ToData serialization, so the Ferroan codec's bytes — key order,
//   round-to-even, LLSD notation — are compared byte for byte.
// - privacy: the same script on the same kind of prim whose owner mask is
//   Move|Transfer, so the key set by name is not full-perm:
//   AssetKeyIfFullPerm answers NULL_KEY where the root section answers the
//   key, and the inventory name still answers where the material is in the
//   prim's inventory. Every state line matches the root section's: the
//   permissions gate the key read and nothing else.
// - linkset: a root and a child, the script in the root, the child's state
//   read from the parts the scene holds. llSetLinkRenderMaterial over the
//   child (its faces take the root's inventory material), over LINK_SET (the
//   root's face zero and the child's face zero take the key material), over
//   a link past the last prim (nothing changes); the llIsLinkGLTFMaterial
//   reads over the child, over the unconditional link constants and over the
//   absent link; and the two override writes, one to the child's face zero
//   and one to the root's face zero by link number. The state lines carry
//   both parts, so a write that hit the wrong prim fails the compare.
// - phlox: the script the pinned engine cannot compile — it calls the three
//   functions builtins.txt does not declare (llRenderMaterial,
//   llGetMaterialOverride, llGetLinkGLTFOverrides; Phlox declares all three,
//   Defaults.cs 4241/4538/4709, and Phlox's llSetLinkGLTFOverrides answers
//   whether a face changed where the engine's declaration says void) — and
//   it observes that answer. It also keeps the live llGetNumberOfSides call
//   in its read-all loop: the replayed scripts drop it for the recorded
//   count as a constant, because Ferroan binds no body to the engine's
//   declaration (builtins.txt 163) and a region-start script that calls it
//   faults. The part carries seeded overrides the script
//   reads before its writes clear them: the root's face one holds
//   "{'mf':r0.5}", parseable; the child's face zero holds "not llsd at all",
//   which does not parse; and the child's face one holds "[i1,i2,i3]", an
//   array of integers — bare integers are not notation values ('1' and '0'
//   are the booleans, an integer takes the `i` prefix, NotationLLSD.cs
//   43/55), so this is the seed that parses: the pin's `is OSDMap` test
//   (22376) fails without a catch, the entry adds nothing, `glgononmap`
//   answers the empty dump and `glgonull`'s text is unchanged by it. The
//   cases pin
//   llGetLinkGLTFOverrides' face filter,
//   its skip of a part whose overrides list is null — `renderall`'s material
//   write takes the root's only seeded override with it and the pin's `Put`
//   nulls the list when its last entry leaves (GltfMaterialOverride.cs 375),
//   so the later `glgonull` LINK_SET read passes the root and answers the
//   child — its readable-key renames and its OSD.ToString() values (the JSON
//   array text, the real's general format, the boolean's 1), llGetMaterialOverride's
//   verbatim data and empty answer, the `(byte)` cast both override reads
//   apply to an out-of-range face (LSLSystemAPI.cs 21394, 22368) — `gmoalias`
//   and `glgoalias` ask for face 256 and alias onto face zero's data, where a
//   widened compare would answer nothing — and the ALL_SIDES short-circuit
//   beside each cast, which `gmoall` pins for `llGetMaterialOverride` (the
//   list read's half rides on `glgobreak` and `glgonull`) — the
//   full-parameter override write —
//   whose data string pins the whole ToData order and the round-to-even
//   midpoint (metallic 0.0625 answers 0.062, where half-up would answer
//   0.063) — the value readers' clamps, `ovrclamp` writing metallic 4.0,
//   roughness -1.0 and a base colour of <5.0, -2.0, 0.5> whose stored data
//   carries r1, r0 and r1/r0/r0.5 where a dropped clamp stores the raw
//   numbers (LSLSystemAPI.cs 20082, 20098) — the wrong-type and
//   out-of-range rejections, `ovrbadtype` and `ovrbadmode` (the alpha mode's
//   bound is GltfAlphaMode's range, 20114; the first also pins that a valid
//   pair ahead of a refused one stores nothing) — the key-typed unset,
//   `ovrkeyclear` clearing face zero's base colour with `(key)""`: Phlox's
//   lists hold keys as strings (`llGetListEntryType` 16126-16129), so the
//   pin's `GltfUnset` (20050) takes the empty key as the empty string and
//   clears the field, the stored data coming back without `bc` and the write
//   answering 1, where a reader that took only `ListValue::Text` as the unset
//   would answer 0 and keep the stored colour — and the four error paths,
//   whose ShoutError texts are recorded as `error` lines: Ferroan has no
//   shout channel, so those four lines are evidence of the pin's behavior
//   and nothing in Ferroan reproduces them (docs/found/Q505.md).
//
// What no recording can carry, the Ferroan tests beside the replay carry:
// the pin's ScriptSleep(200) inside llSetRenderMaterial and
// llSetLinkRenderMaterial (invisible: the write lands before the sleep and
// the pump absorbs it), TriggerScriptChangedEvent(Changed.MATERIAL) (the pin
// posts a CHANGED event the scripts here have no handler for; Ferroan has no
// mid-drive changed delivery), and the gone part's null-host answers.
//
// The answers are the script's own text — llSay lines on channel 0, hex
// encoded — and the state lines the harness reads off the parts the scene
// holds, after the run. gltf.lsl, gltf-linkset.lsl and gltf-phlox.lsl are
// the three scripts, the three *-cases.txt the name and expression of every
// case. The Rust compare in
// crates/ferroan-scene/src/frame/tests/gltf_replay.rs replays the three
// engine-declared sections on the Ferroan frame through the region-start path
// and reads the parts back through the frame; the phlox section is matched by
// frame-level scene-call tests, one per case, because no engine here compiles
// that script.
//
// The section runs rezz into the placed part (TaskInventoryHelpers.AddScript
// plus the engine's OnRezScript through reflection, the harness's
// RezScriptInto), which is the rez entry; the answers are the engine's and
// the part's, not the region start's — the Ferroan compare runs the
// region-start entry the bridge's part owner serves.

namespace Ferroan.ScriptOracle;

internal static partial class Program
{
    private sealed class GltfSet : RecordingSet
    {
        public override string Name => "gltf";

        public override string Record(string revision, bool yengine) => RunGltf(revision, yengine);

        public override IEnumerable<(string Name, string Text)> Inputs =>
            new[] {
                ("gltf.lsl", GltfScript),
                ("gltf-cases.txt", CasesText(GltfCases)),
                ("gltf-linkset.lsl", GltfLinksetScript),
                ("gltf-linkset-cases.txt", CasesText(GltfLinksetCases)),
                ("gltf-phlox.lsl", GltfPhloxScript),
                ("gltf-phlox-cases.txt", CasesText(GltfPhloxCases)),
            };
    }

    // ── The pinned ids of this set, distinct from every other set's ──────────

    // The root prim of every section and the linkset's child.
    private static readonly UUID GltfRoot = new("00000000-0000-0000-0000-000050500001");
    private static readonly UUID GltfChild = new("00000000-0000-0000-0000-000050500002");

    // The material the prim's inventory names "Q505Mat", the material only a
    // key resolves (never an inventory item), and the inventory item's own id.
    private const string GltfMatName = "Q505Mat";
    private static readonly UUID GltfMatAsset = new("00000000-0000-0000-0000-0000505000a1");
    private static readonly UUID GltfMatKey = new("00000000-0000-0000-0000-0000505000a2");
    private static readonly UUID GltfMatItem = new("00000000-0000-0000-0000-0000505000b1");

    // The null key the clear case sets and the reads answer.
    private const string GltfNullKey = "00000000-0000-0000-0000-000000000000";

    // The phlox section's seeded overrides: parseable, unparseable and
    // parsed-but-not-a-map data — the last adds nothing to the list read,
    // the pin's `is OSDMap` test failing without a catch (22376).
    private const string GltfSeedRoot = "{'mf':r0.5}";
    private const string GltfSeedChild = "not llsd at all";
    private const string GltfSeedNonMap = "[i1,i2,i3]";

    // The owner masks the sections set: the default full permissions, and the
    // privacy section's Move|Transfer, which is not full.
    private static readonly uint GltfFullMask =
        (uint)(global::OpenSim.Framework.PermissionMask.All | global::OpenSim.Framework.PermissionMask.Export);
    private static readonly uint GltfPartialMask =
        (uint)(global::OpenSim.Framework.PermissionMask.Move | global::OpenSim.Framework.PermissionMask.Transfer);

    // ── The root and privacy cases (the five declared functions) ─────────────

    // The sequence helpers every write case calls. SM sets a material and
    // reads the face back — the read is the write's proof. ALL sets over
    // every face and reads them all, so the ALL_SIDES write's spread is the
    // answer. OVRL makes an override write an expression that answers "done":
    // the pinned engine declares llSetLinkGLTFOverrides void, so the script
    // calls it as a statement and the state lines carry what it stored.
    // READALL's loop bound is the recorded side count as a constant: the
    // pinned SLua engine declares llGetNumberOfSides (builtins.txt 163) but
    // no Ferroan binding carries a body to it, and a region-start script
    // that calls it faults — the phlox-only script, which the pin alone
    // compiles, keeps the live call. The pin's own count is the recording's
    // `sides` line, and the bounds cases pin Ferroan's: face 6 reads
    // NULL_KEY, and faces 0-5 read the material back.
    private const string GltfHelpers =
        "string SM(string m, integer f)\n{\n    llSetRenderMaterial(m, f);\n    return llGetRenderMaterial(f);\n}\n\n"
        + "string READALL()\n{\n    integer f = 0;\n    string s = \"\";\n    for (f = 0; f < 6; f = f + 1)\n    {\n        s = s + \" \" + llGetRenderMaterial(f);\n    }\n    return s;\n}\n\n"
        + "string ALL(string m)\n{\n    llSetRenderMaterial(m, ALL_SIDES);\n    return READALL();\n}\n\n"
        + "string OVRL(integer link, integer face, list params)\n{\n    llSetLinkGLTFOverrides(link, face, params);\n    return \"done\";\n}\n\n";

    private static readonly (string Name, string Expr)[] GltfCases =
    {
        ("get0", "llGetRenderMaterial(0) + \" \" + llGetRenderMaterial(1)"),
        ("oor", "llGetRenderMaterial(6) + \" \" + llGetRenderMaterial(-2)"),
        ("byname", "SM(\"" + GltfMatName + "\", 0)"),
        ("allsides", "llGetRenderMaterial(ALL_SIDES)"),
        ("f1nil", "llGetRenderMaterial(1)"),
        ("bykey", "SM(\"" + GltfMatKey + "\", 1)"),
        ("allset", "ALL(\"" + GltfMatName + "\")"),
        ("clear0", "SM(\"" + GltfNullKey + "\", 0)"),
        ("afterclear", "READALL()"),
        ("restore0", "SM(\"" + GltfMatName + "\", 0)"),
        ("islink", "(string)llIsLinkGLTFMaterial(LINK_THIS, 0) + \" \" + (string)llIsLinkGLTFMaterial(LINK_THIS, ALL_SIDES)"),
        ("isset", "(string)llIsLinkGLTFMaterial(LINK_SET, 0)"),
        ("isoor", "(string)llIsLinkGLTFMaterial(LINK_THIS, 6)"),
        ("ovrall", "OVRL(LINK_THIS, ALL_SIDES, [OVERRIDE_GLTF_BASE_COLOR_FACTOR, <0.125, 0.25, 0.5>])"),
        ("ovrone", "OVRL(LINK_THIS, 1, [OVERRIDE_GLTF_BASE_COLOR_FACTOR, <0.5, 0.25, 0.75>])"),
        ("ovrunset", "OVRL(LINK_THIS, 2, [OVERRIDE_GLTF_BASE_COLOR_FACTOR, \"\"])"),
        ("matclear3", "SM(\"" + GltfNullKey + "\", 3)"),
        ("ovrnomat3", "OVRL(LINK_THIS, 3, [OVERRIDE_GLTF_BASE_COLOR_FACTOR, <0.25, 0.5, 0.75>])"),
        ("remat4", "SM(\"" + GltfMatName + "\", 4)"),
        ("unset4", "OVRL(LINK_THIS, 4, [OVERRIDE_GLTF_BASE_COLOR_FACTOR, \"\"])"),
    };

    // ── The linkset cases ────────────────────────────────────────────────────

    // LRM makes an llSetLinkRenderMaterial write an expression the same way
    // OVRL makes the overrides write one: the engine declares both void.
    private const string GltfLinksetHelpers =
        "string LRM(integer link, string m, integer f)\n{\n    llSetLinkRenderMaterial(link, m, f);\n    return \"done\";\n}\n\n"
        + GltfHelpers;

    private static readonly (string Name, string Expr)[] GltfLinksetCases =
    {
        ("isset", "(string)llIsLinkGLTFMaterial(LINK_SET, 0)"),
        ("childempty", "(string)llIsLinkGLTFMaterial(2, 0)"),
        ("setchild", "LRM(2, \"" + GltfMatName + "\", ALL_SIDES)"),
        ("ischild", "(string)llIsLinkGLTFMaterial(2, 0) + \" \" + (string)llIsLinkGLTFMaterial(2, ALL_SIDES)"),
        ("setset", "LRM(LINK_SET, \"" + GltfMatKey + "\", 0)"),
        ("allother", "(string)llIsLinkGLTFMaterial(LINK_ALL_OTHERS, 0)"),
        ("allchildren", "(string)llIsLinkGLTFMaterial(LINK_ALL_CHILDREN, 0)"),
        ("oor", "(string)llIsLinkGLTFMaterial(99, 0)"),
        ("setoor", "LRM(99, \"" + GltfMatName + "\", 0)"),
        ("ovrchild", "OVRL(2, 0, [OVERRIDE_GLTF_BASE_COLOR_FACTOR, <0.5, 0.25, 0.75>])"),
        ("ovrroot", "OVRL(1, 0, [OVERRIDE_GLTF_BASE_COLOR_FACTOR, <0.25, 0.5, 0.75>])"),
    };

    // ── The phlox cases (all eight functions) ────────────────────────────────

    // GLGO answers an llGetLinkGLTFOverrides list as its dumped text, GMO an
    // llGetMaterialOverride string, RM an llRenderMaterial write proved by
    // the root's own faces, UNRES the read after a material that resolves to
    // nothing, and BADP the answer of an override write whose first parameter
    // is not a constant. The full-parameter write in ovrset is the pin's
    // ToData order pinned whole: base color, emissive, metallic (0.0625 at
    // three digits, the round-to-even midpoint), roughness, alpha mode, alpha
    // cutoff and double sided.
    private const string GltfPhloxHelpers =
        "string GLGO(integer link, integer face)\n{\n    return llDumpList2String(llGetLinkGLTFOverrides(link, face), \"|\");\n}\n\n"
        + "string GMO(integer face)\n{\n    return llGetMaterialOverride(face, []);\n}\n\n"
        + "string READALL()\n{\n    integer f = 0;\n    string s = \"\";\n    for (f = 0; f < llGetNumberOfSides(); f = f + 1)\n    {\n        s = s + \" \" + llGetRenderMaterial(f);\n    }\n    return s;\n}\n\n"
        + "string RM(string m)\n{\n    llRenderMaterial(m);\n    return READALL();\n}\n\n"
        + "string UNRES()\n{\n    llSetRenderMaterial(\"no-such-material\", 0);\n    return llGetRenderMaterial(0);\n}\n\n"
        + "string BADP()\n{\n    return (string)llSetLinkGLTFOverrides(LINK_ROOT, 0, [\"not-an-int\", <1,2,3>]);\n}\n\n";

    private const string GltfFullOverride =
        "[OVERRIDE_GLTF_BASE_COLOR_FACTOR, <0.5, 0.25, 0.75>,"
        + " OVERRIDE_GLTF_EMISSIVE_FACTOR, <0.125, 0.25, 0.5>,"
        + " OVERRIDE_GLTF_METALLIC_FACTOR, 0.0625,"
        + " OVERRIDE_GLTF_ROUGHNESS_FACTOR, 0.75,"
        + " OVERRIDE_GLTF_BASE_ALPHA_MODE, 2,"
        + " OVERRIDE_GLTF_BASE_ALPHA_MASK, 0.5,"
        + " OVERRIDE_GLTF_BASE_DOUBLE_SIDED, 1]";

    private static readonly (string Name, string Expr)[] GltfPhloxCases =
    {
        ("glgoseed", "GLGO(2, 0)"),
        ("glgobreak", "GLGO(LINK_SET, ALL_SIDES)"),
        ("glgone", "GLGO(2, 5)"),
        ("glgononmap", "GLGO(2, 1)"),
        ("renderall", "RM(\"" + GltfMatName + "\")"),
        ("glgonull", "GLGO(LINK_SET, ALL_SIDES)"),
        ("ovrset", "(string)llSetLinkGLTFOverrides(LINK_ROOT, 0, " + GltfFullOverride + ")"),
        ("ovrface", "(string)llSetLinkGLTFOverrides(LINK_ROOT, 99, [OVERRIDE_GLTF_BASE_COLOR_FACTOR, <0.5, 0.25, 0.75>])"),
        ("ovrempty", "(string)llSetLinkGLTFOverrides(LINK_ROOT, 0, [])"),
        ("ovrclamp", "(string)llSetLinkGLTFOverrides(LINK_ROOT, 2, [OVERRIDE_GLTF_METALLIC_FACTOR, 4.0, OVERRIDE_GLTF_ROUGHNESS_FACTOR, -1.0, OVERRIDE_GLTF_BASE_COLOR_FACTOR, <5.0, -2.0, 0.5>])"),
        ("ovrbadtype", "(string)llSetLinkGLTFOverrides(LINK_ROOT, 2, [OVERRIDE_GLTF_METALLIC_FACTOR, 0.5, OVERRIDE_GLTF_METALLIC_FACTOR, \"x\"])"),
        ("ovrbadmode", "(string)llSetLinkGLTFOverrides(LINK_ROOT, 3, [OVERRIDE_GLTF_BASE_ALPHA_MODE, 7])"),
        ("gmostored", "GMO(0)"),
        ("gmonone", "GMO(1)"),
        ("gmoalias", "GMO(256)"),
        ("gmoall", "GMO(ALL_SIDES)"),
        ("glgoparsed", "GLGO(LINK_ROOT, 0)"),
        ("glgoalias", "GLGO(LINK_ROOT, 256)"),
        ("unres", "UNRES()"),
        ("badparam", "BADP()"),
        ("ovrkeyclear", "(string)llSetLinkGLTFOverrides(LINK_ROOT, 0, [OVERRIDE_GLTF_BASE_COLOR_FACTOR, (key)\"\"])"),
    };

    // ── The scripts ──────────────────────────────────────────────────────────

    // The script: the helpers, then one llSay line per case in list order.
    private static string GltfScript => GltfBuild(GltfHelpers, GltfCases);

    private static string GltfLinksetScript => GltfBuild(GltfLinksetHelpers, GltfLinksetCases);

    private static string GltfPhloxScript => GltfBuild(GltfPhloxHelpers, GltfPhloxCases);

    private static string GltfBuild(string helpers, (string Name, string Expr)[] cases)
    {
        var sb = new StringBuilder(helpers);
        sb.Append("default\n{\n    state_entry()\n    {\n");
        foreach (var (name, expr) in cases)
        {
            sb.Append("        llSay(0, \"").Append(name).Append(" \" + ").Append(expr).Append(");\n");
        }
        sb.Append("    }\n}\n");
        return sb.ToString();
    }

    // ── The run ──────────────────────────────────────────────────────────────

    /// <summary>
    /// The four sections, one harness each: the solo prim's own materials and
    /// overrides through the declared five, the same script on a part whose
    /// owner mask is not full, the linkset's two prims through the link
    /// numbers, and the script only Phlox compiles.
    /// </summary>
    private static string RunGltf(string revision, bool yengine)
    {
        var sb = new StringBuilder();
        Line(sb, "pin " + revision);
        RunGltfSolo(sb, "root", yengine, GltfFullMask);
        RunGltfSolo(sb, "privacy", yengine, GltfPartialMask);
        RunGltfLinkset(sb, "linkset", yengine, seed: false);
        RunGltfLinkset(sb, "phlox", yengine, seed: true);
        return sb.ToString();
    }

    /// <summary>
    /// A harness for the gltf sections: the chat throttle's config the said
    /// runs use and the ChatModule that records every llSay and every shout.
    /// </summary>
    private static SchedulerHarness GltfHarness(bool yengine)
    {
        var h = new SchedulerHarness(cfg => cfg.AddConfig("Chat"), withYEngine: yengine);
        RequireEngines(h, yengine);
        SceneHelpers.SetupSceneModules(h.Scene, h.Config, new ChatModule());
        return h;
    }

    /// <summary>
    /// One solo section: the prim with the material item and the given owner
    /// mask, the root/privacy script rezzed into it. The state lines carry the
    /// part's final render materials and override data; a replay section that
    /// shouted would fail here, because Ferroan has no shout channel.
    /// </summary>
    private static void RunGltfSolo(StringBuilder sb, string section, bool yengine, uint ownerMask)
    {
        using var h = GltfHarness(yengine);
        var part = new SceneObjectPart(Owner, PrimitiveBaseShape.Default, Vector3.Zero, Quaternion.Identity, Vector3.Zero)
        {
            Name = PrimName,
            UUID = GltfRoot,
        };
        var group = new SceneObjectGroup(part);
        h.Scene.AddNewSceneObject(group, false);
        group.AbsolutePosition = PrimAt;
        part.OwnerMask = ownerMask;
        AddGltfMaterialItem(part);
        var run = RunGltfScript(h, part, section, GltfScript, GltfCases.Length, shout: 0);
        Line(sb, "section " + section);
        Line(sb, "engine " + h.Engine.Name);
        Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(GltfScript))));
        Line(sb, "sides " + part.GetNumberOfSides());
        Line(sb, "prim root " + GltfRoot + " owner " + Owner + " mask " + part.OwnerMask.ToString("x8", CultureInfo.InvariantCulture));
        WriteGltfSaid(sb, run.Said);
        WriteGltfPartState(sb, "root", part);
        Line(sb, "queue " + run.Queue);
    }

    /// <summary>
    /// The linkset and phlox sections: the root and the child as pinned parts,
    /// the script in the root, the material item in the root. The phlox run
    /// seeds the two overrides the script reads before its writes clear them,
    /// and records the seeds as `seed` lines so the Ferroan tests build the
    /// same starting state; its four error paths shout, and the run requires
    /// exactly those four shouts.
    /// </summary>
    private static void RunGltfLinkset(StringBuilder sb, string section, bool yengine, bool seed)
    {
        using var h = GltfHarness(yengine);
        var root = new SceneObjectPart(Owner, PrimitiveBaseShape.Default, Vector3.Zero, Quaternion.Identity, Vector3.Zero)
        {
            Name = PrimName,
            UUID = GltfRoot,
        };
        var rootGroup = new SceneObjectGroup(root);
        h.Scene.AddNewSceneObject(rootGroup, false);
        rootGroup.AbsolutePosition = PrimAt;
        var child = new SceneObjectPart(Owner, PrimitiveBaseShape.Default, Vector3.Zero, Quaternion.Identity, Vector3.Zero)
        {
            Name = "Child",
            UUID = GltfChild,
        };
        var childGroup = new SceneObjectGroup(child);
        h.Scene.AddNewSceneObject(childGroup, false);
        // OnRezScript resolves the script's host through the scene's own
        // lookup (PhloxEngine.cs), so a child the scene no longer resolves
        // after the link would rez into a null host; the run fails here
        // instead of recording it.
        rootGroup.LinkToGroup(childGroup);
        Require(h.Scene.GetSceneObjectPart(child.LocalId) != null,
            "the scene does not resolve the child part after linking");
        AddGltfMaterialItem(root);
        if (seed)
        {
            root.Shape.RenderMaterials = new Primitive.RenderMaterials
            {
                overrides = new[] {
                    new Primitive.RenderMaterials.RenderMaterialOverrideEntry { te_index = 1, data = GltfSeedRoot },
                },
            };
            child.Shape.RenderMaterials = new Primitive.RenderMaterials
            {
                overrides = new[] {
                    new Primitive.RenderMaterials.RenderMaterialOverrideEntry { te_index = 0, data = GltfSeedChild },
                    new Primitive.RenderMaterials.RenderMaterialOverrideEntry { te_index = 1, data = GltfSeedNonMap },
                },
            };
        }
        var script = seed ? GltfPhloxScript : GltfLinksetScript;
        var cases = seed ? GltfPhloxCases : GltfLinksetCases;
        var run = RunGltfScript(h, root, section, script, cases.Length, shout: seed ? 4 : 0);
        Line(sb, "section " + section);
        Line(sb, "engine " + h.Engine.Name);
        Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(script))));
        Line(sb, "sides " + root.GetNumberOfSides());
        Line(sb, "prim root " + GltfRoot + " owner " + Owner + " mask " + root.OwnerMask.ToString("x8", CultureInfo.InvariantCulture));
        Line(sb, "prim child " + GltfChild + " owner " + Owner + " mask " + child.OwnerMask.ToString("x8", CultureInfo.InvariantCulture));
        if (seed)
        {
            Line(sb, "seed root-materials present");
            Line(sb, "seed root-override 1 " + Hex(Encoding.UTF8.GetBytes(GltfSeedRoot)));
            Line(sb, "seed child-materials present");
            Line(sb, "seed child-override 0 " + Hex(Encoding.UTF8.GetBytes(GltfSeedChild)));
            Line(sb, "seed child-override 1 " + Hex(Encoding.UTF8.GetBytes(GltfSeedNonMap)));
        }
        WriteGltfSaid(sb, run.Said);
        WriteGltfPartState(sb, "root", root);
        WriteGltfPartState(sb, "child", child);
        Line(sb, "queue " + run.Queue);
    }

    /// <summary>
    /// The material item every section's root carries: the name the by-name
    /// cases set and the asset id the entry lines answer. GetInventoryItem
    /// matches Type and Name (SceneObjectPartInventory.cs 1174), so the item
    /// is a Material asset of that name at the pinned ids.
    /// </summary>
    private static void AddGltfMaterialItem(SceneObjectPart part)
    {
        var item = new TaskInventoryItem
        {
            Name = GltfMatName,
            AssetID = GltfMatAsset,
            ItemID = GltfMatItem,
            Type = (int)global::OpenMetaverse.AssetType.Material,
            InvType = (int)global::OpenMetaverse.InventoryType.Material,
        };
        part.Inventory.AddInventoryItem(item, true);
    }

    /// <summary>
    /// One section's run: rez the script into <paramref name="part"/>, pump
    /// until it said every case and waits, and record the lines and the queue.
    /// <paramref name="shout"/> is how many DEBUG_CHANNEL shouts the section
    /// must have made — zero for the replayed sections, whose cases all
    /// resolve, and four for the phlox section's error paths. The run fails
    /// loudly unless the script settled on every case.
    /// </summary>
    private static (List<(int Channel, string Message)> Said, int Queue) RunGltfScript(
        SchedulerHarness h, SceneObjectPart part, string section, string script, int caseCount, int shout)
    {
        // The compiler's own verdict first: a script that does not compile
        // never reaches an interpreter, and the loader drops the load to the
        // engine's log, which the run cannot see, so the run says it here —
        // the OSSL set's compile section's own check.
        var compiler = PhloxCompiler.Compile(script);
        Require(!compiler.HasErrors(), $"the {section} script does not compile: {compiler.Report}");
        // The rez resolves the script's host through the scene's own lookup
        // (PhloxEngine.cs 807), so the part must be live before the script
        // goes in, and the item must land in its inventory.
        Require(h.Scene.GetSceneObjectPart(part.LocalId) != null,
            "the scene does not resolve the part before the rez");
        UUID item = h.RezScriptInto(part, script);
        Require(part.Inventory.GetInventoryItem(item) != null,
            "the script item is not in the part's inventory after the rez");
        var tap = new EventTap(h, item);
        if (!tap.PumpUntil(
                () => h.SaidOn.Count(s => s.Channel == 0) >= caseCount && h.RunStateOf(item) == "Waiting",
                Cap))
            throw new InvalidOperationException("the gltf script did not say every case: " + h.Diagnose(item));
        // A fixed window after it, so a line that comes later is recorded too.
        tap.PumpFor(TimeSpan.FromMilliseconds(500));
        if (h.RunStateOf(item) != "Waiting")
            throw new InvalidOperationException("the gltf script is " + h.RunStateOf(item));
        int said = h.SaidOn.Count(s => s.Channel == 0);
        if (said != caseCount)
            throw new InvalidOperationException($"the gltf run said {said} channel-0 lines, not {caseCount}");
        int errors = h.SaidOn.Count(s => s.Channel == DebugChannel);
        if (errors != shout)
            throw new InvalidOperationException($"the gltf run shouted {errors} times, not {shout}");
        return (h.SaidOn.ToList(), tap.Queue().Count);
    }

    /// <summary>One section's said lines on channel 0 and its shouts, as hex.</summary>
    private static void WriteGltfSaid(StringBuilder sb, List<(int Channel, string Message)> said)
    {
        foreach (var (channel, message) in said)
        {
            if (channel == 0)
                Line(sb, "said 0 " + Hex(Encoding.UTF8.GetBytes(message)));
            else if (channel == DebugChannel)
                Line(sb, "error " + Hex(Encoding.UTF8.GetBytes(message)));
            else
                throw new InvalidOperationException("the gltf script said on channel " + channel);
        }
    }

    /// <summary>
    /// One part's final state, as the recording's state lines: whether the
    /// part carries a materials object at all (the MatOvrd column's presence),
    /// every face's render-material entry, and the stored overrides in order,
    /// each one's data hex-encoded. The ferroan compare reads the same three
    /// things back through the frame.
    /// </summary>
    private static void WriteGltfPartState(StringBuilder sb, string prefix, SceneObjectPart part)
    {
        int sides = part.GetNumberOfSides();
        var shape = part.Shape;
        Line(sb, prefix + "-materials " + (shape.RenderMaterials is not null ? "present" : "none"));
        for (int face = 0; face < sides; face++)
            Line(sb, prefix + "-material " + face + " " + GltfMaterialOverride.GetRenderMaterial(shape, face));
        var overrides = shape.RenderMaterials?.overrides;
        if (overrides is null)
        {
            Line(sb, prefix + "-overrides none");
            return;
        }
        foreach (var ovr in overrides)
        {
            Require(ovr.data is not null, "a stored override carries no data");
            Line(sb, prefix + "-override " + ovr.te_index + " " + Hex(Encoding.UTF8.GetBytes(ovr.data)));
        }
    }
}