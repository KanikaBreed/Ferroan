// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// link-inventory-getters.txt: Q557's seven of P4.G27.1's nine link inventory
// getters — the two Q432d's link-inventory set already recorded
// (iwGetLinkInventoryKey and iwGetLinkInventoryCreator, LSLSystemAPI.cs
// 6016-6026 and 6031-6042 at Pin10 7dbaf74dd6d4c520d31875b7e37a31fade29323a)
// are left to that set — recorded on the pin's Phlox engine over
// `GetLinkParts` (7050-7080) and each selected prim's task inventory. Three
// sections:
//
// - solo: one prim (its LinkNum 0) carrying items of seven asset types and
//   the running script, so iwGetLinkInventoryNumber counts every type and the
//   empty ones, iwGetLinkInventoryType answers each item's asset type,
//   iwGetLinkInventoryName reads the LSL order of one prim, and the three
//   by-name reads answer the item's own description, its own last owner and
//   the prim's last owner. iwGetLinkInventoryPermMask runs over an object
//   item whose five permission words all differ, at every index 0..4, at an
//   index outside them and at a negative one; its NextPermissions word is
//   above 2^31, so the pin's unchecked `(int)` cast (5993-6012) answers a
//   negative number and a clamping implementation answers a different one.
//   The description miss answers the empty text and says nothing — the
//   difference from llGetInventoryDesc (5472-5480), whose miss runs
//   ShoutError — and the run fails on any debug-channel line, so the silence
//   is asserted and not only recorded.
// - link: a root and a child, the script in the root. The child's items answer
//   from the root's script at link 2, which is what makes the read a link read
//   and not a prim read; iwGetLinkInventoryNumber(LINK_SET) is the sum of the
//   two prims' counts; and the permission mask is the row's one genuinely new
//   rule — the AND across the selection (5989-5992). The two prims hold one
//   name under different current words (the root's Transfer|Modify
//   0x6000, the child's Modify|Copy 0xC000, Util.cs 78-80), so the answer is
//   Modify 0x4000, which is neither prim's and which an implementation that
//   answered the first, the last or an OR of the two would not record. The
//   same name read by name over LINK_SET answers the root's last owner and not
//   the child's, which is the selection's LinkNum order (7056-7058) and the
//   walk's first match. The name order is the other: the merged LSL order of
//   the four textures (b, c, m, z) differs from the root's own (m, z) at every
//   index, so a per-prim sort records different lines. A link number past the
//   prim count selects nothing and each of the seven answers its own empty —
//   0, -1, the empty text, NULL_KEY, -1 and the empty name — with no shout
//   anywhere.
// - child: the same linkset with the script in the child. iwGetLastOwner has
//   no link argument and answers `m_host.LastOwnerID` (5125), so the only way
//   to show it follows the caller is to call it from a prim that is not the
//   root: the child answers its own last owner, not the root's, and the two
//   selection cases beside it (LINK_ALL_OTHERS finding the root's item,
//   LINK_THIS not) pin the selectors from a child.
//
// Every item is added through the part's own `AddInventoryItem` at this set's
// pinned ids, with its type, description, creator, last owner and permission
// words set on the literal, and the script item through the pin's own
// `TaskInventoryHelpers.AddScript` at the section's own pinned item and asset
// pair — one pair per section, because the loader's disk bytecode cache is
// keyed by the asset id alone (PhloxScriptLoader.cs 622-668, 1217-1221) and
// every harness of one process shares the bytecode folder, so two sections
// rezzing at one asset would run one script's bytecode in both — all of it
// before the
// rez, because the inventory's update is not a neutral write
// (SceneObjectPartInventory.cs 1429-1441: it fires
// `TriggerScriptChangedEvent(Changed.INVENTORY)` and refuses a zeroed asset)
// and because a load the loader has already posted is dropped when the item's
// asset id moves under it (PhloxScriptLoader.cs 862-867, 515-522). The three
// last owners the reads answer are set apart on purpose: the root's, the
// child's and three items' are five different ids, and none of them is the
// harness owner's, so an implementation reading the owner, the creator or the
// wrong prim records a different line.
//
// The answers are the script's own text: one llSay line per case on channel 0,
// the case name then the answer in brackets so an empty one is visibly empty,
// and the queue is 0 everywhere because none of the seven posts a script
// event. link-inventory-getters-solo.lsl and its two siblings are the scripts
// and the case lists name and express every case. The Rust compare in
// crates/ferroan-scene/src/frame/tests/link_inventory_getters_replay.rs
// replays the three sections on the Ferroan frame through the region-start
// path, the entry the bridge's part owner serves.

namespace Ferroan.ScriptOracle;

internal static partial class Program
{
    private sealed class LinkInventoryGettersSet : RecordingSet
    {
        public override string Name => "link-inventory-getters";

        public override string Record(string revision, bool yengine) => RunLigGetters(revision, yengine);

        public override IEnumerable<(string Name, string Text)> Inputs =>
            new[] {
                ("link-inventory-getters-solo.lsl", LigSoloScript),
                ("link-inventory-getters-solo-cases.txt", CasesText(LigSoloCases)),
                ("link-inventory-getters-link.lsl", LigLinkScript),
                ("link-inventory-getters-link-cases.txt", CasesText(LigLinkCases)),
                ("link-inventory-getters-child.lsl", LigChildScript),
                ("link-inventory-getters-child-cases.txt", CasesText(LigChildCases)),
            };
    }

    // ── The pinned ids of this set, distinct from every other set's ────────────

    // The two prims of the linkset sections, and the solo section's prim,
    // which is the root.
    private static readonly UUID LigRoot = new("00000000-0000-0000-0000-000055700001");
    private static readonly UUID LigChild = new("00000000-0000-0000-0000-000055700002");

    // The items' ids and assets, in the order the sections add them.
    private static readonly UUID LigTexAItem = new("00000000-0000-0000-0000-000055700101");
    private static readonly UUID LigTexAAsset = new("00000000-0000-0000-0000-000055700201");
    private static readonly UUID LigTexFirstItem = new("00000000-0000-0000-0000-000055700102");
    private static readonly UUID LigTexFirstAsset = new("00000000-0000-0000-0000-000055700202");
    private static readonly UUID LigTexA2Item = new("00000000-0000-0000-0000-000055700103");
    private static readonly UUID LigTexA2Asset = new("00000000-0000-0000-0000-000055700203");
    private static readonly UUID LigTexZzItem = new("00000000-0000-0000-0000-000055700104");
    private static readonly UUID LigTexZzAsset = new("00000000-0000-0000-0000-000055700204");
    private static readonly UUID LigSoundItem = new("00000000-0000-0000-0000-000055700105");
    private static readonly UUID LigSoundAsset = new("00000000-0000-0000-0000-000055700205");
    private static readonly UUID LigCardItem = new("00000000-0000-0000-0000-000055700106");
    private static readonly UUID LigCardAsset = new("00000000-0000-0000-0000-000055700206");
    private static readonly UUID LigLandItem = new("00000000-0000-0000-0000-000055700107");
    private static readonly UUID LigLandAsset = new("00000000-0000-0000-0000-000055700207");
    private static readonly UUID LigAnimItem = new("00000000-0000-0000-0000-000055700108");
    private static readonly UUID LigAnimAsset = new("00000000-0000-0000-0000-000055700208");
    private static readonly UUID LigMaskItem = new("00000000-0000-0000-0000-000055700109");
    private static readonly UUID LigMaskAsset = new("00000000-0000-0000-0000-000055700209");
    // The running script's item and asset, one pair per section. The loader's
    // disk bytecode cache is keyed by the asset id alone — GetCachePath
    // (PhloxScriptLoader.cs 1217-1221) and TryStartFromDiskCache (622-668)
    // load whatever bytecode the asset id holds, with no check against the
    // request's text — and every harness of one process shares one bytecode
    // folder (SchedulerHarness.BytecodeDirForCaller, the owner being the whole
    // program), so one asset id across the three sections hands the second and
    // third sections the first section's compiled script instead of their own:
    // the link section of the first recording run of this set said the solo
    // script's forty-one lines where it has twenty-four cases. A real region
    // never rezzes two texts at one asset id — a save gives the item a new
    // asset — so the pin's cache is right and the set was wrong.
    private static readonly UUID LigSoloScriptItem = new("00000000-0000-0000-0000-00005570010b");
    private static readonly UUID LigSoloScriptAsset = new("00000000-0000-0000-0000-00005570020b");
    private static readonly UUID LigLinkScriptItem = new("00000000-0000-0000-0000-00005570010c");
    private static readonly UUID LigLinkScriptAsset = new("00000000-0000-0000-0000-00005570020c");
    private static readonly UUID LigChildScriptItem = new("00000000-0000-0000-0000-00005570010d");
    private static readonly UUID LigChildScriptAsset = new("00000000-0000-0000-0000-00005570020d");
    // The linkset sections' items: one name the two prims share, the root's
    // own, the child's own, and the four textures whose merged order the
    // section reads.
    private static readonly UUID LigSharedRootItem = new("00000000-0000-0000-0000-000055700111");
    private static readonly UUID LigSharedRootAsset = new("00000000-0000-0000-0000-000055700211");
    private static readonly UUID LigSharedChildItem = new("00000000-0000-0000-0000-000055700112");
    private static readonly UUID LigSharedChildAsset = new("00000000-0000-0000-0000-000055700212");
    private static readonly UUID LigRootOnlyItem = new("00000000-0000-0000-0000-000055700113");
    private static readonly UUID LigRootOnlyAsset = new("00000000-0000-0000-0000-000055700213");
    private static readonly UUID LigChildNoteItem = new("00000000-0000-0000-0000-000055700114");
    private static readonly UUID LigChildNoteAsset = new("00000000-0000-0000-0000-000055700214");
    private static readonly UUID LigTexMItem = new("00000000-0000-0000-0000-000055700115");
    private static readonly UUID LigTexMAsset = new("00000000-0000-0000-0000-000055700215");
    private static readonly UUID LigTexZItem = new("00000000-0000-0000-0000-000055700116");
    private static readonly UUID LigTexZAsset = new("00000000-0000-0000-0000-000055700216");
    private static readonly UUID LigTexBItem = new("00000000-0000-0000-0000-000055700117");
    private static readonly UUID LigTexBAsset = new("00000000-0000-0000-0000-000055700217");
    private static readonly UUID LigTexCItem = new("00000000-0000-0000-0000-000055700118");
    private static readonly UUID LigTexCAsset = new("00000000-0000-0000-0000-000055700218");

    // The five last owners the reads answer, none of them the harness owner's:
    // the two prims', the card's, the script item's and the child's note's.
    private static readonly UUID LigRootLast = new("00000000-0000-0000-0000-000055700301");
    private static readonly UUID LigChildLast = new("00000000-0000-0000-0000-000055700302");
    private static readonly UUID LigCardLast = new("00000000-0000-0000-0000-000055700303");
    private static readonly UUID LigScriptLast = new("00000000-0000-0000-0000-000055700304");
    private static readonly UUID LigChildNoteLast = new("00000000-0000-0000-0000-000055700305");

    // The two creators the sections set.
    private static readonly UUID LigCreator1 = new("00000000-0000-0000-0000-000055700401");
    private static readonly UUID LigCreator2 = new("00000000-0000-0000-0000-000055700402");

    // Util.cs 78-80: Transfer 1<<13, Modify 1<<14, Copy 1<<15. The linkset
    // sections hold the one shared name under two current words that overlap in
    // Modify alone — the root's Transfer|Modify, the child's Modify|Copy — so
    // the LINK_SET perm mask ANDs to Modify, a word neither prim holds, and the
    // three mask cases record that AND beside each prim's own word.
    private const uint LigTransferModifyPerms = 0x00006000;
    private const uint LigModifyCopyPerms = 0x0000C000;
    private const uint LigCopyPerms = 0x00008000;

    // The mask item's five permission words, all different so every mask index
    // answers a different number. The first four are below 2^31, as Q447's set
    // keeps them; the fifth is above it on purpose, so the pin's unchecked
    // `(int)` cast (5993-6012) answers -8192 and a clamping or saturating
    // implementation answers 4294959104 or 2147483647 instead.
    private const uint LigMaskBase = 0x1111_1111;
    private const uint LigMaskCurrent = 0x2222_2222;
    private const uint LigMaskGroup = 0x3333_3333;
    private const uint LigMaskEveryone = 0x4444_4444;
    private const uint LigMaskNext = 0xFFFF_E000;

    // The sound item's CurrentPermissions: every bit but copy, so the item the
    // key read of Q432d's set would refuse is present here as a type case only.
    private const uint LigSoundCurrent = 0x7fff_ffff & ~LigCopyPerms;

    // ── The cases ────────────────────────────────────────────────────────────

    /// <summary>
    /// The LSL expression that prints <paramref name="expr"/>'s answer in
    /// brackets, so an empty one is visibly empty: <c>"[" + expr + "]"</c>.
    /// Named apart from the inventory set's own helper of the same shape.
    /// </summary>
    private static string LigBx(string expr) => "\"[\" + " + expr + " + \"]\"";

    // The solo section's cases: the counts over every type and the empty ones,
    // the type of one item of each, the name order of one prim and its index
    // rules, the five masks of one item and the two outside them, the prim's
    // last owner, the description and the item's last owner, and the two misses
    // — which answer empty and say nothing.
    private static readonly (string Name, string Expr)[] LigSoloCases =
    {
        ("num_all", LigBx("(string)iwGetLinkInventoryNumber(0, -1)")),
        ("num_texture", LigBx("(string)iwGetLinkInventoryNumber(0, 0)")),
        ("num_notecard", LigBx("(string)iwGetLinkInventoryNumber(0, 7)")),
        ("num_sound", LigBx("(string)iwGetLinkInventoryNumber(0, 1)")),
        ("num_script", LigBx("(string)iwGetLinkInventoryNumber(0, 10)")),
        ("num_missing_type", LigBx("(string)iwGetLinkInventoryNumber(0, 999)")),

        ("type_texture", LigBx("(string)iwGetLinkInventoryType(0, \"a\")")),
        ("type_first", LigBx("(string)iwGetLinkInventoryType(0, \"1st\")")),
        ("type_notecard", LigBx("(string)iwGetLinkInventoryType(0, \"Q557Card\")")),
        ("type_sound", LigBx("(string)iwGetLinkInventoryType(0, \"Q557Snd\")")),
        ("type_landmark", LigBx("(string)iwGetLinkInventoryType(0, \"Q557Land\")")),
        ("type_object", LigBx("(string)iwGetLinkInventoryType(0, \"Q557Mask\")")),
        ("type_animation", LigBx("(string)iwGetLinkInventoryType(0, \"Q557Anim\")")),
        ("type_script", LigBx("(string)iwGetLinkInventoryType(0, \"Q557Script\")")),
        ("type_missing", LigBx("(string)iwGetLinkInventoryType(0, \"Q557Nope\")")),
        ("type_exact_case", LigBx("(string)iwGetLinkInventoryType(0, \"A\")")),

        ("mask_base", LigBx("(string)iwGetLinkInventoryPermMask(0, \"Q557Mask\", 0)")),
        ("mask_current", LigBx("(string)iwGetLinkInventoryPermMask(0, \"Q557Mask\", 1)")),
        ("mask_group", LigBx("(string)iwGetLinkInventoryPermMask(0, \"Q557Mask\", 2)")),
        ("mask_everyone", LigBx("(string)iwGetLinkInventoryPermMask(0, \"Q557Mask\", 3)")),
        ("mask_next", LigBx("(string)iwGetLinkInventoryPermMask(0, \"Q557Mask\", 4)")),
        ("mask_invalid", LigBx("(string)iwGetLinkInventoryPermMask(0, \"Q557Mask\", 5)")),
        ("mask_negative", LigBx("(string)iwGetLinkInventoryPermMask(0, \"Q557Mask\", -1)")),
        ("mask_missing_item", LigBx("(string)iwGetLinkInventoryPermMask(0, \"Q557Nope\", 0)")),

        // The four texture names, inserted scrambled, read back by index in
        // Halcyon's InvNameComparer order (5385-5409); then the index rules
        // and the ALL order across all ten items, the last of them at index 9.
        ("name_tex_0", LigBx("iwGetLinkInventoryName(0, 0, 0)")),
        ("name_tex_1", LigBx("iwGetLinkInventoryName(0, 0, 1)")),
        ("name_tex_2", LigBx("iwGetLinkInventoryName(0, 0, 2)")),
        ("name_tex_3", LigBx("iwGetLinkInventoryName(0, 0, 3)")),
        ("name_tex_past", LigBx("iwGetLinkInventoryName(0, 0, 4)")),
        ("name_tex_99", LigBx("iwGetLinkInventoryName(0, 0, 99)")),
        ("name_tex_neg", LigBx("iwGetLinkInventoryName(0, 0, -1)")),
        ("name_all_first", LigBx("iwGetLinkInventoryName(0, -1, 0)")),
        ("name_all_last", LigBx("iwGetLinkInventoryName(0, -1, 9)")),
        ("name_notecard", LigBx("iwGetLinkInventoryName(0, 7, 0)")),
        ("name_missing_type", LigBx("iwGetLinkInventoryName(0, 5, 0)")),

        ("prim_last_owner", LigBx("(string)iwGetLastOwner()")),
        // The description read carries no case for an item whose description
        // is null. The pin's body returns `kvp.Value.Description` with no
        // `?? string.Empty` arm (6263, where llGetInventoryDesc's is at 5477),
        // and an item the add path never gave one holds null, so the engine
        // pushes a null operand and stops the script: the run cannot survive
        // the case, and the recording cannot hold it. Ferroan's stored row is
        // never null and answers the stored text; docs/found/Q557.md records
        // the divergence and docs/tranquillity-bugs/ the shape.
        ("desc_card", LigBx("iwGetLinkInventoryDesc(0, \"Q557Card\")")),
        ("desc_missing", LigBx("iwGetLinkInventoryDesc(0, \"Q557Nope\")")),
        ("item_last_owner", LigBx("(string)iwGetLinkInventoryLastOwner(0, \"Q557Card\")")),
        ("item_last_owner_script", LigBx("(string)iwGetLinkInventoryLastOwner(0, \"Q557Script\")")),
        ("item_last_owner_missing", LigBx("(string)iwGetLinkInventoryLastOwner(0, \"Q557Nope\")")),
    };

    // The linkset section's cases: the child's items answered from the root's
    // script, the counts that tell the selections apart, the AND mask beside
    // each prim's own word, the shared name's first match in link order, the
    // merged name order beside the root's own, and the past-the-count link's
    // seven empty answers.
    private static readonly (string Name, string Expr)[] LigLinkCases =
    {
        ("child_type", LigBx("(string)iwGetLinkInventoryType(2, \"Q557ChildNote\")")),
        ("child_desc", LigBx("iwGetLinkInventoryDesc(2, \"Q557ChildNote\")")),
        ("child_last_owner", LigBx("(string)iwGetLinkInventoryLastOwner(2, \"Q557ChildNote\")")),
        ("set_number", LigBx("(string)iwGetLinkInventoryNumber(LINK_SET, -1)")),
        ("this_number", LigBx("(string)iwGetLinkInventoryNumber(LINK_THIS, -1)")),
        ("child_number", LigBx("(string)iwGetLinkInventoryNumber(2, -1)")),

        ("mask_and", LigBx("(string)iwGetLinkInventoryPermMask(LINK_SET, \"Q557Shared\", 1)")),
        ("mask_root", LigBx("(string)iwGetLinkInventoryPermMask(0, \"Q557Shared\", 1)")),
        ("mask_child", LigBx("(string)iwGetLinkInventoryPermMask(2, \"Q557Shared\", 1)")),
        ("mask_set_missing", LigBx("(string)iwGetLinkInventoryPermMask(LINK_SET, \"Q557Nope\", 1)")),

        // The shared name read by name over the whole selection. GetLinkParts
        // orders the selection by LinkNum (7056-7058) and every by-name walk
        // answers the first match, so this is the root's last owner and not the
        // child's: a last-match, an unordered or a reversed walk records
        // another id.
        ("set_last_owner", LigBx("(string)iwGetLinkInventoryLastOwner(LINK_SET, \"Q557Shared\")")),

        ("name_merged_0", LigBx("iwGetLinkInventoryName(LINK_SET, 0, 0)")),
        ("name_merged_1", LigBx("iwGetLinkInventoryName(LINK_SET, 0, 1)")),
        ("name_merged_2", LigBx("iwGetLinkInventoryName(LINK_SET, 0, 2)")),
        ("name_merged_3", LigBx("iwGetLinkInventoryName(LINK_SET, 0, 3)")),
        ("name_root_1", LigBx("iwGetLinkInventoryName(0, 0, 1)")),
        ("name_child_0", LigBx("iwGetLinkInventoryName(2, 0, 0)")),

        ("oob_number", LigBx("(string)iwGetLinkInventoryNumber(5, -1)")),
        ("oob_type", LigBx("(string)iwGetLinkInventoryType(5, \"Q557ChildNote\")")),
        ("oob_desc", LigBx("iwGetLinkInventoryDesc(5, \"Q557ChildNote\")")),
        ("oob_last_owner", LigBx("(string)iwGetLinkInventoryLastOwner(5, \"Q557ChildNote\")")),
        ("oob_mask", LigBx("(string)iwGetLinkInventoryPermMask(5, \"Q557Shared\", 1)")),
        ("oob_name", LigBx("iwGetLinkInventoryName(5, -1, 0)")),
        ("oob_prim_last_owner", LigBx("(string)iwGetLastOwner()")),
    };

    // The child section's cases: the caller's own prim answers the last owner,
    // and the two selectors answer from a child.
    private static readonly (string Name, string Expr)[] LigChildCases =
    {
        ("child_prim_last_owner", LigBx("(string)iwGetLastOwner()")),
        ("this_number", LigBx("(string)iwGetLinkInventoryNumber(LINK_THIS, -1)")),
        ("set_number", LigBx("(string)iwGetLinkInventoryNumber(LINK_SET, -1)")),
        ("others_type", LigBx("(string)iwGetLinkInventoryType(LINK_ALL_OTHERS, \"Q557RootOnly\")")),
        ("this_type", LigBx("(string)iwGetLinkInventoryType(LINK_THIS, \"Q557RootOnly\")")),
        ("child_name", LigBx("iwGetLinkInventoryName(LINK_THIS, -1, 0)")),
    };

    // ── The scripts ──────────────────────────────────────────────────────────

    // One llSay line per case, the case name then the bracketed answer, in
    // list order.
    private static string LigBuild((string Name, string Expr)[] cases)
    {
        var sb = new StringBuilder();
        sb.Append("default\n{\n    state_entry()\n    {\n");
        foreach (var (name, expr) in cases)
        {
            sb.Append("        llSay(0, \"").Append(name).Append(" \" + ").Append(expr).Append(");\n");
        }
        sb.Append("    }\n}\n");
        return sb.ToString();
    }

    private static string LigSoloScript => LigBuild(LigSoloCases);

    private static string LigLinkScript => LigBuild(LigLinkCases);

    private static string LigChildScript => LigBuild(LigChildCases);

    // ── The runs ──────────────────────────────────────────────────────────────

    /// <summary>
    /// The three sections, each on its own harness: the seven reads over one
    /// prim, over a root and a child with the script in the root, and over the
    /// same linkset with the script in the child.
    /// </summary>
    private static string RunLigGetters(string revision, bool yengine)
    {
        var sb = new StringBuilder();
        Line(sb, "pin " + revision);
        RunLigSolo(sb, yengine);
        RunLigLink(sb, yengine);
        RunLigChild(sb, yengine);
        return sb.ToString();
    }

    /// <summary>
    /// The solo section: the prim with items of seven asset types, the running
    /// script among them, and the seven reads' answers over it.
    /// </summary>
    private static void RunLigSolo(StringBuilder sb, bool yengine)
    {
        using var h = LigHarness(yengine);
        var part = LigPart(LigRoot, PrimName);
        var group = new SceneObjectGroup(part);
        h.Scene.AddNewSceneObject(group, false);
        group.AbsolutePosition = PrimAt;
        // The prim's own last owner, set apart from the harness owner's so the
        // read cannot answer the owner by accident.
        part.LastOwnerID = LigRootLast;
        LigAddSoloItems(part);

        var script = LigSoloScript;
        // The tap before the rez, so its work-arrived hook is installed when
        // the engine posts the load rather than after it.
        var tap = new EventTap(h, LigSoloScriptItem);
        UUID item = LigRezScript(h, part, "solo", script, LigSoloScriptItem, LigSoloScriptAsset);
        var (said, queue) = LigPump(h, tap, item, "solo", LigSoloCases.Length);
        Line(sb, "section solo");
        Line(sb, "engine " + h.Engine.Name);
        Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(script))));
        LigWriteSaid(sb, said);
        Line(sb, "queue " + queue);
    }

    /// <summary>
    /// The solo section's items: four texture names inserted scrambled, the
    /// sound, the notecard with its creator and last owner, the landmark, the
    /// animation, the mask object with its five words and the script's own —
    /// ten rows, every one of them with a description, because the pin's
    /// description read stops the script on one without.
    /// </summary>
    private static void LigAddSoloItems(SceneObjectPart part)
    {
        foreach (var (name, item, asset) in new[]
                 {
                     ("a", LigTexAItem, LigTexAAsset),
                     ("1st", LigTexFirstItem, LigTexFirstAsset),
                     ("A2", LigTexA2Item, LigTexA2Asset),
                     ("zz", LigTexZzItem, LigTexZzAsset),
                 })
        {
            LigAddItem(part, name, item, asset, OpenMetaverse.AssetType.Texture,
                OpenMetaverse.InventoryType.Texture, null, "sort", null, null);
        }

        LigAddItem(part, "Q557Snd", LigSoundItem, LigSoundAsset, OpenMetaverse.AssetType.Sound,
            OpenMetaverse.InventoryType.Sound, LigCreator1, "snd desc", null, LigSoundCurrent);
        LigAddItem(part, "Q557Card", LigCardItem, LigCardAsset, OpenMetaverse.AssetType.Notecard,
            OpenMetaverse.InventoryType.Notecard, LigCreator1, "card desc", LigCardLast, null);
        LigAddItem(part, "Q557Land", LigLandItem, LigLandAsset, OpenMetaverse.AssetType.Landmark,
            OpenMetaverse.InventoryType.Landmark, LigCreator1, "land desc", null, null);
        LigAddItem(part, "Q557Anim", LigAnimItem, LigAnimAsset, OpenMetaverse.AssetType.Animation,
            OpenMetaverse.InventoryType.Animation, LigCreator1, "anim desc", null, null);
        // The mask item's five words, all different, set on the item the
        // inventory holds directly — the way the pin's own perm-mask test
        // mutates the item it added (LinkInventoryOrderTests.cs 91) — because
        // the inventory's update is not a neutral write.
        var mask = LigAddItem(part, "Q557Mask", LigMaskItem, LigMaskAsset,
            OpenMetaverse.AssetType.Object, OpenMetaverse.InventoryType.Object, LigCreator1,
            "mask desc", null, LigMaskCurrent);
        mask.BasePermissions = LigMaskBase;
        mask.CurrentPermissions = LigMaskCurrent;
        mask.GroupPermissions = LigMaskGroup;
        mask.EveryonePermissions = LigMaskEveryone;
        mask.NextPermissions = LigMaskNext;
        // No eleventh item carrying a null description: the pin's description
        // read cannot answer one without stopping the script (the case list's
        // comment above), so a row for it would sit in the fixture unread on
        // the pin's side and empty on this side's. The ids step from 0109 to
        // 010b for that reason, and the script item keeps 010b.
    }

    /// <summary>
    /// The linkset section: the root and the child as pinned parts, the child's
    /// item added while it is still its own group, the link, and the script in
    /// the root.
    /// </summary>
    private static void RunLigLink(StringBuilder sb, bool yengine)
    {
        using var h = LigHarness(yengine);
        var root = LigPart(LigRoot, PrimName);
        var rootGroup = new SceneObjectGroup(root);
        h.Scene.AddNewSceneObject(rootGroup, false);
        rootGroup.AbsolutePosition = PrimAt;
        root.LastOwnerID = LigRootLast;
        var child = LigPart(LigChild, "Child");
        var childGroup = new SceneObjectGroup(child);
        h.Scene.AddNewSceneObject(childGroup, false);
        child.LastOwnerID = LigChildLast;

        // The child's items go in while the child is still its own group, so
        // the add cannot land on the wrong part's inventory.
        LigAddSharedItems(child, true);
        LigAddSharedItems(root, false);

        // OnRezScript resolves the script's host through the scene's own
        // lookup (PhloxEngine.cs 807), so a child the scene no longer resolves
        // after the link would rez into a null host; the run fails here instead
        // of recording it.
        rootGroup.LinkToGroup(childGroup);
        Require(h.Scene.GetSceneObjectPart(child.LocalId) != null,
            "the scene does not resolve the child part after linking");

        var script = LigLinkScript;
        var tap = new EventTap(h, LigLinkScriptItem);
        UUID item = LigRezScript(h, root, "link", script, LigLinkScriptItem, LigLinkScriptAsset);
        var (said, queue) = LigPump(h, tap, item, "link", LigLinkCases.Length);
        Line(sb, "section link");
        Line(sb, "engine " + h.Engine.Name);
        Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(script))));
        LigWriteSaid(sb, said);
        Line(sb, "queue " + queue);
    }

    /// <summary>
    /// The child section: the same two prims with the script rezzed into the
    /// child, so the prim's own last owner and the two selectors answer from a
    /// prim that is not the root.
    /// </summary>
    private static void RunLigChild(StringBuilder sb, bool yengine)
    {
        using var h = LigHarness(yengine);
        var root = LigPart(LigRoot, PrimName);
        var rootGroup = new SceneObjectGroup(root);
        h.Scene.AddNewSceneObject(rootGroup, false);
        rootGroup.AbsolutePosition = PrimAt;
        root.LastOwnerID = LigRootLast;
        var child = LigPart(LigChild, "Child");
        var childGroup = new SceneObjectGroup(child);
        h.Scene.AddNewSceneObject(childGroup, false);
        child.LastOwnerID = LigChildLast;
        // The same two inventories as the link section, so the only difference
        // between the two sections is the prim the script runs in.
        LigAddSharedItems(child, true);
        LigAddSharedItems(root, false);
        rootGroup.LinkToGroup(childGroup);
        Require(h.Scene.GetSceneObjectPart(child.LocalId) != null,
            "the scene does not resolve the child part after linking");

        var script = LigChildScript;
        var tap = new EventTap(h, LigChildScriptItem);
        UUID item = LigRezScript(h, child, "child", script, LigChildScriptItem, LigChildScriptAsset);
        var (said, queue) = LigPump(h, tap, item, "child", LigChildCases.Length);
        Line(sb, "section child");
        Line(sb, "engine " + h.Engine.Name);
        Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(script))));
        LigWriteSaid(sb, said);
        Line(sb, "queue " + queue);
    }

    /// <summary>
    /// The linkset sections' shared items: the name both prims hold under
    /// different current words — the root's Transfer|Modify and the
    /// child's Modify|Copy, so the AND is Modify and neither prim's — and, for
    /// the root, the textures whose merged order the section reads.
    /// </summary>
    private static void LigAddSharedItems(SceneObjectPart part, bool child)
    {
        if (child)
        {
            LigAddItem(part, "Q557Shared", LigSharedChildItem, LigSharedChildAsset,
                OpenMetaverse.AssetType.Notecard, OpenMetaverse.InventoryType.Notecard, LigCreator2,
                "shared desc", LigChildNoteLast, LigModifyCopyPerms);
            LigAddItem(part, "Q557ChildNote", LigChildNoteItem, LigChildNoteAsset,
                OpenMetaverse.AssetType.Notecard, OpenMetaverse.InventoryType.Notecard, LigCreator2,
                "child desc", LigChildNoteLast, null);
            LigAddItem(part, "b", LigTexBItem, LigTexBAsset, OpenMetaverse.AssetType.Texture,
                OpenMetaverse.InventoryType.Texture, null, "sort", null, null);
            LigAddItem(part, "c", LigTexCItem, LigTexCAsset, OpenMetaverse.AssetType.Texture,
                OpenMetaverse.InventoryType.Texture, null, "sort", null, null);
            return;
        }
        LigAddItem(part, "Q557Shared", LigSharedRootItem, LigSharedRootAsset,
            OpenMetaverse.AssetType.Notecard, OpenMetaverse.InventoryType.Notecard, LigCreator1,
            "shared desc", LigCardLast, LigTransferModifyPerms);
        LigAddItem(part, "Q557RootOnly", LigRootOnlyItem, LigRootOnlyAsset,
            OpenMetaverse.AssetType.Notecard, OpenMetaverse.InventoryType.Notecard, LigCreator1,
            "root only", null, null);
        LigAddItem(part, "m", LigTexMItem, LigTexMAsset, OpenMetaverse.AssetType.Texture,
            OpenMetaverse.InventoryType.Texture, null, "sort", null, null);
        LigAddItem(part, "z", LigTexZItem, LigTexZAsset, OpenMetaverse.AssetType.Texture,
            OpenMetaverse.InventoryType.Texture, null, "sort", null, null);
    }

    /// <summary>
    /// One item of <paramref name="part"/>'s task inventory at the section's
    /// pinned ids, its type, description, creator, last owner and current
    /// permissions set on the literal, and the stored item handed back for a
    /// caller that sets more on it. The words go on the item the inventory
    /// holds directly, never through its update: the update is not a neutral
    /// write (SceneObjectPartInventory.cs 1429-1441).
    /// </summary>
    private static TaskInventoryItem LigAddItem(
        SceneObjectPart part, string name, UUID item, UUID asset,
        OpenMetaverse.AssetType type, OpenMetaverse.InventoryType invType,
        UUID? creator, string? description, UUID? lastOwner, uint? current)
    {
        var literal = new TaskInventoryItem
        {
            Name = name,
            AssetID = asset,
            ItemID = item,
            Type = (int)type,
            InvType = (int)invType,
        };
        if (creator.HasValue)
        {
            literal.CreatorID = creator.Value;
        }
        if (description != null)
        {
            literal.Description = description;
        }
        if (lastOwner.HasValue)
        {
            literal.LastOwnerID = lastOwner.Value;
        }
        if (current.HasValue)
        {
            literal.CurrentPermissions = current.Value;
        }
        part.Inventory.AddInventoryItem(literal, true);
        var added = part.Inventory.GetInventoryItem(item);
        Require(added != null, $"the item {name} is not in the part's inventory after the add");
        // The add renames an item whose name the inventory already holds
        // (SceneObjectPartInventory.cs 1027-1035), which would silently move
        // every by-name case of this section onto another item.
        Require(added.Name == name, $"the item did not keep the name {name}");
        Require(added.Type == (int)type, $"the item {name} did not keep its asset type");
        return added;
    }

    /// <summary>
    /// The harness every section runs on: the chat throttle's config the said
    /// runs use and the ChatModule that records every llSay.
    /// </summary>
    private static SchedulerHarness LigHarness(bool yengine)
    {
        var h = new SchedulerHarness(cfg => cfg.AddConfig("Chat"), withYEngine: yengine);
        RequireEngines(h, yengine);
        SceneHelpers.SetupSceneModules(h.Scene, h.Config, new ChatModule());
        return h;
    }

    private static SceneObjectPart LigPart(UUID uuid, string name) =>
        new(Owner, PrimitiveBaseShape.Default, Vector3.Zero, Quaternion.Identity, Vector3.Zero)
        {
            Name = name,
            UUID = uuid,
        };

    /// <summary>
    /// The section's rez: the compiler's own verdict first (a script that does
    /// not compile never reaches an interpreter, and the loader drops the load
    /// to the engine's log, which the run cannot see), then the part's liveness
    /// the rez resolves its host through (PhloxEngine.cs 807), then the script
    /// item itself at the section's own pinned ids — added before the engine
    /// sees it, with its own last owner set on the item the add returned, the
    /// way Q432d's set zeroes the permissions of the item it rezzes. The ids
    /// are the section's own pair: the loader's disk cache keys its bytecode by
    /// the asset id alone and the bytecode folder is shared by every harness of
    /// the process, so a second section rezzing at the first section's asset
    /// would run the first section's compiled script (the constants' comment
    /// carries the measurement).
    /// </summary>
    private static UUID LigRezScript(SchedulerHarness h, SceneObjectPart part, string section,
        string script, UUID item, UUID asset)
    {
        var compiler = PhloxCompiler.Compile(script);
        Require(!compiler.HasErrors(), $"the {section} script does not compile: {compiler.Report}");
        Require(h.Scene.GetSceneObjectPart(part.LocalId) != null,
            "the scene does not resolve the part before the rez");
        var added = TaskInventoryHelpers.AddScript(
            h.Scene.AssetService, part, item, asset, "Q557Script", script);
        Require(added != null, "the script item was not added");
        Require(added.ItemID == item, "the script item is not at the pinned item id");
        added.LastOwnerID = LigScriptLast;
        var stored = part.Inventory.GetInventoryItem(item);
        Require(stored != null, "the script item is not in the part's inventory after the add");
        Require(stored.LastOwnerID == LigScriptLast,
            "the script item's last owner did not take the pinned value");
        Require(stored.AssetID == asset,
            "the script item's asset id did not take the pinned value");
        RezScriptAtLig(h, part, item, script);
        return item;
    }

    /// <summary>
    /// Hand a script item that is already in <paramref name="part"/>'s
    /// inventory to the engine: its private <c>OnRezScript</c>, invoked exactly
    /// as the harness's own <c>RezScriptInto</c> invokes it
    /// (SchedulerHarness.cs 311-319), which is the entry the region's script
    /// rez reaches.
    /// </summary>
    private static void RezScriptAtLig(SchedulerHarness h, SceneObjectPart part, UUID item, string script)
    {
        MethodInfo rez = h.Engine.GetType().GetMethod("OnRezScript", BindingFlags.NonPublic | BindingFlags.Instance);
        Require(rez != null, "the engine has no OnRezScript");
        rez.Invoke(h.Engine, new object[] { part.LocalId, item, script, 0, false, h.Engine.Name, 0 });
        Require(part.Inventory.GetInventoryItem(item) != null,
            "the script item is not in the part's inventory after the rez");
    }

    /// <summary>
    /// One section's pump: until every case said and the script waits, then a
    /// fixed window so a line that comes later is recorded too. The run holds
    /// every say on channel 0 and fails on any other channel, and the
    /// debug-channel count must be zero: none of the seven reads shouts, which
    /// is the description miss's whole difference from
    /// <c>llGetInventoryDesc</c>'s, so a run that shouts fails here rather than
    /// recording a line the pin never spoke.
    /// </summary>
    private static (List<(int Channel, string Message)> Said, int Queue) LigPump(
        SchedulerHarness h, EventTap tap, UUID item, string section, int caseCount)
    {
        // Pumped with the harness's own pump, not the tap's: this set records
        // what the script said and the queue it left, and nothing about when an
        // event arrived, so the tap is held here for its queue read alone (and
        // for LigView's numbers when a section stops). The tap's pump would also
        // check the interpreter's running event against the events the tap saw,
        // and the rez's state_entry reaches the scheduler from the engine's pool
        // lane rather than from this thread, so that check can stop a run whose
        // post the wrap did not catch in time — a guard over an ordering this
        // recording does not make. Twenty-four sets pump with the harness and no
        // tap at all; Base64.cs 198 and 225-301 is the shape.
        bool settled;
        try
        {
            settled = h.PumpUntil(
                () => h.SaidOn.Count(s => s.Channel == 0) >= caseCount && h.RunStateOf(item) == "Waiting",
                Cap);
            h.PumpFor(TimeSpan.FromMilliseconds(500));
        }
        catch (InvalidOperationException error)
        {
            throw new InvalidOperationException(
                $"the {section} section stopped in its pump: {error.Message} {LigView(h, tap, item)}", error);
        }
        if (!settled)
            throw new InvalidOperationException(
                $"the {section} script did not say every case: {LigView(h, tap, item)}");
        if (h.RunStateOf(item) != "Waiting")
            throw new InvalidOperationException($"the {section} script is " + h.RunStateOf(item));
        foreach (var (channel, _) in h.SaidOn)
        {
            if (channel != 0)
                throw new InvalidOperationException(
                    $"the {section} script said on channel {channel}; none of the seven reads shouts");
        }
        int said = h.SaidOn.Count(s => s.Channel == 0);
        if (said != caseCount)
            throw new InvalidOperationException($"the {section} run said {said} channel-0 lines, not {caseCount}");
        return (h.SaidOn.ToList(), tap.Queue().Count);
    }

    /// <summary>
    /// What the engine and the tap say about a section that stopped, for the
    /// failure message. <see cref="SchedulerHarness.Diagnose"/> reads its item
    /// off the harness's own prim, so its <c>invItem</c> says nothing about a
    /// section's part; the tap's own numbers are beside it — the hook count is
    /// the count of posts the scheduler announced through <c>m_WorkArrived</c>,
    /// so zero means the post the tap never saw did not go through it, and the
    /// pending list says whether the event is still there and whether it was
    /// wrapped.
    /// </summary>
    private static string LigView(SchedulerHarness h, EventTap tap, UUID item)
        => "status=" + h.StatusOf(item)
           + " runState=" + h.RunStateOf(item)
           + " onRunQueue=" + h.IsOnRunQueue(item)
           + " hookCalls=" + tap.HookCalls
           + " saw=[" + string.Join("; ", tap.Saw) + "]"
           + " completed=[" + string.Join("; ", tap.Log) + "]"
           + " pending=" + tap.PendingDump()
           + " " + h.Diagnose(item);

    /// <summary>
    /// The said lines in the order they fired, each with its channel, as hex —
    /// the encoding the other link-inventory recordings use.
    /// </summary>
    private static void LigWriteSaid(StringBuilder sb, List<(int Channel, string Message)> said)
    {
        foreach (var (channel, message) in said)
        {
            Line(sb, "said " + channel + " " + Hex(Encoding.UTF8.GetBytes(message)));
        }
    }
}