// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// iw-search.txt: Q558's five P4.G27.2 calls — iwSearchInventory,
// iwSearchLinkInventory, iwSearchLinksByName, iwSearchLinksByDesc and
// iwRemoveLinkInventory — recorded on the pin's Phlox engine
// (LSLSystemAPI.cs 5954-5957, 5958-5971, 6043-6063, 18492-18511 and
// 18512-18531 at Pin10 7dbaf74dd6d4c520d31875b7e37a31fade29323a), four
// sections, each on its own harness and its own linkset of a root and two
// children:
//
// - search: iwSearchLinkInventory over the whole selection and over one link,
//   iwSearchInventory as the forward it is, every match type the two accept
//   (-2 INCLUDE, -1 EQUAL, 0 HEAD, 1 TAIL, 2 REGEX), a pattern that matches
//   nothing, the asset-type filter over a notecard and a texture, a link past
//   the prim count, and the three refused match types — 3 and 4 each shouting
//   Halcyon's text through LSLError (277) and 5 shouting nothing, the pin's own
//   test recording exactly that (LinkInventoryOrderTests.cs 117-124). Seven
//   items go in, six notecards and one texture. Four of the six names are the
//   pin's own order test's — `1`, `_x`, `A` and `b`, from its `Shuffled` and
//   `InLslOrder` pair (32-33) — and `ab` and `ba` are the two that make the five
//   match types answer five different lists, the texture giving the type filter
//   something to find. They are scattered over the three prims, so the answer's
//   LSL order (InvNameComparer 5385-5409 over SortedInventoryNames 5412-5425)
//   is the recorded one and neither the selection's order nor an ordinal sort
//   answers the same line: ordinal puts "A" (0x41) before "_x" (0x5F), Halcyon's
//   table puts "_" (37) before "A" (39), and `A` before `ab` only because a name
//   sorts before a longer one it begins. The pin's own
//   `SearchesAndLinkNamesAreInLslOrderAcrossEveryPrim` (46-61) is the same shape
//   at one level less: `LINK_SET` over four names answers them in LSL order and
//   `iwSearchInventory` answers the two on the calling prim alone.
// - child: `iwSearchInventory` from a script rezzed into the **first child**
//   instead of the root, which is the only way to tell the pin's forward of
//   `m_host.LinkNum` (5956) from a hard-coded root selection — the root's link
//   number 1 is exactly `LINK_ROOT`, so every case above runs from a part where
//   the two agree. Here the child's own two notecards come back, the root's
//   `root-card` comes back only to `LINK_SET` from the same script, and a
//   pattern that matches the root's name alone answers empty where a hard-coded
//   root would answer `[root-card]`.
// - links: iwSearchLinksByName and iwSearchLinksByDesc over the same linkset's
//   three prims — the whole group in LinkNum order, the two texts each
//   searches, the interleaved link-number-and-text answer, linksOnly 0 against
//   linksOnly 1, a pattern that matches nothing, and a refused match type from
//   each. The two refuse any type above 2 with their own wording (18495 and
//   18515), so the pair records both texts and a type that is neither 3 nor 4
//   but still refused, which the inventory searches answer silently.
// - remove: iwRemoveLinkInventory from one link and then from LINK_SET, the
//   list after each, a name no prim holds, and an absent link. **Both** children
//   hold two notecards named "card", so every removal above has a name it
//   cannot take all of: the pin's walk breaks after the first hit in a part's
//   inventory (LSLSystemAPI.cs 6050-6058) and its comment carries Halcyon's
//   one-removal-per-prim rule (5498-5503), so `after_a` shows the second copy
//   still on the first child after `remove_link_a` took one, `after_all` shows
//   the second copy still on the second child after `remove_set` took one per
//   prim, and `remove_set_again` plus `after_set_again` show a second LINK_SET
//   removal taking the last one — the rule is per call and not per name ever.
//   The duplicate is reached by a rename, not by a second add: the add runs the
//   name through `FindAvailableInventoryName` (SceneObjectPartInventory.cs
//   1011-1025), which suffixes a name the part already holds ("card 1"), while
//   `UpdateInventoryItem` (1400-1464) sets the name it is given with no such
//   check — so the second "card" is added under a temporary name and renamed,
//   which is the write that puts two items of one name on one part, the shape
//   the `break` guards. Every removal is a notecard on a child, which holds no
//   script: the pin's RemoveInventoryItem fires TriggerScriptChangedEvent(
//   Changed.INVENTORY) only when the part it removes from still holds scripts
//   (SceneObjectPartInventory.cs 1498-1499), and a script-holding part would
//   post an event this row does not record. The pin's own test removes from two
//   children the same way (LinkInventoryOrderTests.cs 81-83).
//
// The answers are the script's own text: one llSay line per case on channel 0,
// the case name then the answer in brackets, and the debug-channel shouts in
// the order the calls ran them — a refused type shouts while its expression
// evaluates, before the say. The list helper renders every element through
// llDumpList2String, which casts each element with the engine's own string
// form, so the two link searches' interleaved integers and text record as the
// numbers beside the names. The search type arguments are the literals 7 and 0,
// `DefaultConstants.cs` 191-202's INVENTORY_NOTECARD and INVENTORY_TEXTURE,
// which are the asset types the items carry; no case searches every type, so
// the script item the rez names from the harness's own counter cannot reach an
// answer. The Rust compare in
// crates/ferroan-scene/src/frame/tests/iw_search_replay.rs replays the four
// sections on the Ferroan frame through the region-start path.

namespace Ferroan.ScriptOracle;

internal static partial class Program
{
    private sealed class IwSearchSet : RecordingSet
    {
        public override string Name => "iw-search";

        public override string Record(string revision, bool yengine) => RunIwSearch(revision, yengine);

        public override IEnumerable<(string Name, string Text)> Inputs =>
            new[] {
                ("iw-search-search.lsl", SearchScript),
                ("iw-search-search-cases.txt", CasesText(SearchCases)),
                ("iw-search-child.lsl", ChildScript),
                ("iw-search-child-cases.txt", CasesText(ChildCases)),
                ("iw-search-links.lsl", LinksScript),
                ("iw-search-links-cases.txt", CasesText(LinksCases)),
                ("iw-search-remove.lsl", RemoveScript),
                ("iw-search-remove-cases.txt", CasesText(RemoveCases)),
            };
    }

    // ── The pinned ids of this set, distinct from every other set's ────────────

    // The linkset's three prims.
    private static readonly UUID IwSRoot = new("00000000-0000-0000-0000-000055800001");
    private static readonly UUID IwSChildA = new("00000000-0000-0000-0000-000055800002");
    private static readonly UUID IwSChildB = new("00000000-0000-0000-0000-000055800003");

    // The three prims' own names and descriptions, which the two link searches
    // read. Chosen so the five match types answer five different lists off each
    // text: HEAD "a" takes the two "a…" names, TAIL "root" the one that ends
    // with it, EQUAL one exactly, INCLUDE "b" the two holding a b, and REGEX
    // "^[ab]a" the two whose first two units are a then a or b then a.
    private const string IwSRootName = "aa-root";
    private const string IwSRootDesc = "alpha root";
    private const string IwSAName = "ab-child";
    private const string IwSADesc = "beta child";
    private const string IwSBName = "ba-leaf";
    private const string IwSBDesc = "gamma leaf";

    // The search section's items: the six notecards and the texture, each at its
    // own item and asset id.
    private static readonly UUID IwSItem1 = new("00000000-0000-0000-0000-000055800101");
    private static readonly UUID IwSItem2 = new("00000000-0000-0000-0000-000055800102");
    private static readonly UUID IwSItem3 = new("00000000-0000-0000-0000-000055800103");
    private static readonly UUID IwSItem4 = new("00000000-0000-0000-0000-000055800104");
    private static readonly UUID IwSItem5 = new("00000000-0000-0000-0000-000055800105");
    private static readonly UUID IwSItem6 = new("00000000-0000-0000-0000-000055800106");
    private static readonly UUID IwSItemTex = new("00000000-0000-0000-0000-000055800107");
    private static readonly UUID IwSAsset1 = new("00000000-0000-0000-0000-000055800201");
    private static readonly UUID IwSAsset2 = new("00000000-0000-0000-0000-000055800202");
    private static readonly UUID IwSAsset3 = new("00000000-0000-0000-0000-000055800203");
    private static readonly UUID IwSAsset4 = new("00000000-0000-0000-0000-000055800204");
    private static readonly UUID IwSAsset5 = new("00000000-0000-0000-0000-000055800205");
    private static readonly UUID IwSAsset6 = new("00000000-0000-0000-0000-000055800206");
    private static readonly UUID IwSAssetTex = new("00000000-0000-0000-0000-000055800207");

    // The remove section's items: two notecards named "card" on each child —
    // the pin's `break` after the first hit (6050-6058) is witnessed only by a
    // prim holding two of one name, and the second is reached by the rename
    // below because the add suffixes a duplicate — one more item each, and the
    // root's own.
    private static readonly UUID IwSCardA = new("00000000-0000-0000-0000-000055800111");
    private static readonly UUID IwSCardB = new("00000000-0000-0000-0000-000055800112");
    private static readonly UUID IwSKeepA = new("00000000-0000-0000-0000-000055800113");
    private static readonly UUID IwSKeepB = new("00000000-0000-0000-0000-000055800114");
    private static readonly UUID IwSKeepRoot = new("00000000-0000-0000-0000-000055800115");
    private static readonly UUID IwSCardA2 = new("00000000-0000-0000-0000-000055800116");
    private static readonly UUID IwSCardB2 = new("00000000-0000-0000-0000-000055800117");
    private static readonly UUID IwSCardAAsset = new("00000000-0000-0000-0000-000055800211");
    private static readonly UUID IwSCardBAsset = new("00000000-0000-0000-0000-000055800212");
    private static readonly UUID IwSKeepAAsset = new("00000000-0000-0000-0000-000055800213");
    private static readonly UUID IwSKeepBAsset = new("00000000-0000-0000-0000-000055800214");
    private static readonly UUID IwSKeepRootAsset = new("00000000-0000-0000-0000-000055800215");
    private static readonly UUID IwSCardA2Asset = new("00000000-0000-0000-0000-000055800216");
    private static readonly UUID IwSCardB2Asset = new("00000000-0000-0000-0000-000055800217");

    // The child section's items: one notecard on the root and two on the first
    // child. The root's is the one that tells the two answers apart — it is the
    // item a hard-coded root selection would return and the child's own search
    // must not.
    private static readonly UUID IwSItemRootCard = new("00000000-0000-0000-0000-000055800121");
    private static readonly UUID IwSItemAOne = new("00000000-0000-0000-0000-000055800122");
    private static readonly UUID IwSItemATwo = new("00000000-0000-0000-0000-000055800123");
    private static readonly UUID IwSAssetRootCard = new("00000000-0000-0000-0000-000055800221");
    private static readonly UUID IwSAssetAOne = new("00000000-0000-0000-0000-000055800222");
    private static readonly UUID IwSAssetATwo = new("00000000-0000-0000-0000-000055800223");

    // The creation date every item of this set carries. `TaskInventoryItem`'s
    // constructor stamps the wall clock (TaskInventoryItem.cs 172-176 at Pin10)
    // and no case reads it, so the pin keeps the recording reproducible and this
    // keeps the section's items identical across the three runs.
    private const uint IwSDate = 1_700_000_558;

    /// <summary>
    /// The section's linkset: three prims added as their own groups and kept as
    /// three, the items going in while each is still separate and the link
    /// running last, so an add cannot land on the wrong part's inventory and the
    /// link numbers are the ones linking leaves — the root 1, the first child 2,
    /// the second 3 (SceneObjectGroup.cs 4394-4398, 4416, 4434).
    /// </summary>
    private sealed class IwLinkset
    {
        public SceneObjectPart Root = null!;
        public SceneObjectPart A = null!;
        public SceneObjectPart B = null!;
        public SceneObjectGroup RootGroup = null!;
        public SceneObjectGroup AGroup = null!;
        public SceneObjectGroup BGroup = null!;
    }

    // ── The scripts ───────────────────────────────────────────────────────────

    /// One list as the script says it: every element in order, comma separated,
    /// brackets so an empty list is visible. Each element goes through the
    /// engine's own string cast, so the two link searches' interleaved integers
    /// and text record as the numbers beside the names.
    private const string IwSListHelper =
        "string L(list l)\n{\n    return \"[\" + llDumpList2String(l, \",\") + \"]\";\n}\n\n";

    // The search section's cases. Every expression is a list answer, so the case
    // prints it through L.
    private static readonly (string Name, string Expr)[] SearchCases =
    {
        // The LSL order across the three prims, and the selection rules.
        ("all_lsl_order", "L(iwSearchLinkInventory(LINK_SET, 7, \"\", -2))"),
        ("link_a_only", "L(iwSearchLinkInventory(2, 7, \"\", -2))"),
        ("link_b_only", "L(iwSearchLinkInventory(3, 7, \"\", -2))"),
        // iwSearchInventory forwards m_host.LinkNum, the root's 1, and
        // GetLinkParts reads 1 as LINK_ROOT, so this is the root's own two names
        // and not the selection's six — the pin's own test at
        // LinkInventoryOrderTests.cs 57-58 answers the same forward.
        ("root_forward", "L(iwSearchInventory(7, \"\", -2))"),
        // A link past the prim count selects nothing (GetLinkParts 7072-7078).
        ("link_past_count", "L(iwSearchLinkInventory(9, 7, \"\", -2))"),
        // The asset-type filter: the texture is on the third prim, so type 0
        // answers it alone and a type nothing carries answers empty. The third
        // prim beside answers all three of its items, which is the -1 arm of
        // `SortedInventoryNames`' filter and not the same answer as type 7's.
        ("type_texture", "L(iwSearchLinkInventory(LINK_SET, 0, \"\", -2))"),
        ("type_all", "L(iwSearchLinkInventory(3, -1, \"\", -2))"),
        ("type_absent", "L(iwSearchLinkInventory(LINK_SET, 999, \"\", -2))"),
        // Each match type the two searches accept, five types over five lists.
        ("mode_include", "L(iwSearchLinkInventory(LINK_SET, 7, \"1\", -2))"),
        ("mode_equal", "L(iwSearchLinkInventory(LINK_SET, 7, \"A\", -1))"),
        ("mode_head", "L(iwSearchLinkInventory(LINK_SET, 7, \"b\", 0))"),
        ("mode_tail", "L(iwSearchLinkInventory(LINK_SET, 7, \"a\", 1))"),
        ("mode_regex", "L(iwSearchLinkInventory(LINK_SET, 7, \"[ab]\", 2))"),
        // A pattern that matches nothing at a type that would otherwise reach
        // every name: the empty selection is the answer, not the empty pattern.
        ("no_match", "L(iwSearchLinkInventory(LINK_SET, 7, \"Q558z\", -2))"),
        // The three refused match types: 3 and 4 shout, 5 shouts nothing, and
        // all three answer the empty list with the script going on.
        ("refused_count", "L(iwSearchLinkInventory(LINK_SET, 7, \"a\", 3))"),
        ("refused_count_regex", "L(iwSearchLinkInventory(LINK_SET, 7, \"a\", 4))"),
        ("refused_above", "L(iwSearchLinkInventory(LINK_SET, 7, \"a\", 5))"),
        // The same refusal at type 5 with the pattern empty, which is the only
        // shape that tells the pin's refusal apart from a search that ran and
        // found nothing: 5962-5967 returns the empty list for every type above
        // 2 before `SortedInventoryNames` is reached, and a fall-through with an
        // empty pattern would answer the whole selection, because
        // `String.IsNullOrEmpty(pattern)` keeps every name before the matcher
        // runs (5968-5969). `refused_above` above cannot show the difference —
        // "a" matches no name at any type, so both answers are the empty list.
        ("refused_above_empty", "L(iwSearchLinkInventory(LINK_SET, 7, \"\", 5))"),
    };

    // The child section's cases, and the reason the section exists. Every other
    // `iwSearchInventory` case in this set runs from a script rezzed into the
    // root, whose link number 1 is exactly `LINK_ROOT`, so a handler that
    // hard-coded the root selection would record every one of those lines
    // unchanged: the forward of `m_host.LinkNum` (5956) and a constant are the
    // same answer there, and `root_forward` above cannot tell them apart. This
    // section rezzes its script into the first child, where the two differ. The
    // three cases are the pair that matters and the pattern that pins it: the
    // child's own two notecards in LSL order, the root's name answered empty
    // from the child and `[root-card]` only from the root, and `LINK_SET` from
    // the same script answering all three — so the two functions read two
    // different selections off one host, which is the whole of what the forward
    // means. Under a hard-coded root the first answers `[root-card]` and so does
    // the second, while the third — which reads no host at all — is the one case
    // that still matches.
    private static readonly (string Name, string Expr)[] ChildCases =
    {
        ("child_forward", "L(iwSearchInventory(7, \"\", -2))"),
        ("child_forward_root_pattern", "L(iwSearchInventory(7, \"root\", -2))"),
        ("child_forward_set", "L(iwSearchLinkInventory(LINK_SET, 7, \"\", -2))"),
    };

    // The link section's cases: the two functions, each over its own text, each
    // at linksOnly 0 and at linksOnly 1, each with a pattern that matches
    // nothing and a refused type. Every mode off a text answers a different
    // selection of the three prims, so a match type taken for another records a
    // line the pin does not speak: off the three names INCLUDE "b" takes the
    // last two, EQUAL "ba-leaf" the third, TAIL "root" the first, HEAD "a" the
    // first two and REGEX "aa-root|ba-leaf" the first and the third; off the
    // three descriptions INCLUDE "e" the last two, EQUAL "gamma leaf" the
    // third, TAIL "child" the second, HEAD "a" the first and REGEX
    // "alpha root|beta child" the first two.
    //
    // The two REGEX patterns are alternations on purpose, and the wrap is the
    // reason. The pin wraps a pattern without grouping — `"^" + pattern + "$"`,
    // 15665 — so the first branch carries the leading anchor alone and the last
    // the trailing one alone: `^aa-root|ba-leaf$` takes the part beginning
    // `aa-root` and the one ending `ba-leaf`, and `^alpha root|beta child$` the
    // same pair off the descriptions. The answer is a union no prefix, suffix,
    // equality or substring test reaches, and the asymmetry is measured and not
    // assumed: a pattern whose second branch was meant to anchor at the start
    // (`alpha|gamma`) matches no description at all and records the first prim
    // alone.
    //
    // The refused types are 3 and 5 from iwSearchLinksByName and 4 from
    // iwSearchLinksByDesc, so a handler that carried one function's wording, or
    // one function's threshold, or the inventory searches' silence above 4,
    // records a line the pin does not speak.
    private static readonly (string Name, string Expr)[] LinksCases =
    {
        ("name_all", "L(iwSearchLinksByName(\"\", 0, 0))"),
        ("name_head", "L(iwSearchLinksByName(\"a\", 0, 0))"),
        ("name_tail", "L(iwSearchLinksByName(\"root\", 1, 0))"),
        ("name_equal", "L(iwSearchLinksByName(\"ba-leaf\", -1, 0))"),
        ("name_include", "L(iwSearchLinksByName(\"b\", -2, 0))"),
        ("name_regex", "L(iwSearchLinksByName(\"aa-root|ba-leaf\", 2, 0))"),
        ("name_links_only", "L(iwSearchLinksByName(\"b\", -2, 1))"),
        ("name_no_match", "L(iwSearchLinksByName(\"Q558z\", -2, 0))"),
        ("name_refused_count", "L(iwSearchLinksByName(\"a\", 3, 0))"),
        ("name_refused_above", "L(iwSearchLinksByName(\"a\", 5, 0))"),
        ("desc_all", "L(iwSearchLinksByDesc(\"\", 0, 0))"),
        ("desc_head", "L(iwSearchLinksByDesc(\"a\", 0, 0))"),
        ("desc_tail", "L(iwSearchLinksByDesc(\"child\", 1, 0))"),
        ("desc_equal", "L(iwSearchLinksByDesc(\"gamma leaf\", -1, 0))"),
        ("desc_include", "L(iwSearchLinksByDesc(\"e\", -2, 0))"),
        ("desc_regex", "L(iwSearchLinksByDesc(\"alpha root|beta child\", 2, 0))"),
        ("desc_links_only", "L(iwSearchLinksByDesc(\"e\", -2, 1))"),
        ("desc_no_match", "L(iwSearchLinksByDesc(\"Q558z\", -2, 0))"),
        ("desc_refused_count_regex", "L(iwSearchLinksByDesc(\"a\", 4, 0))"),
    };

    // The remove section's cases: the name and the statements the case runs. A
    // search says its list; a remove answers void, so it says a fixed line and
    // the recording carries its effect through the search after it.
    private static readonly (string Name, string Expr)[] RemoveCases =
    {
        ("before_all", "llSay(0, \"before_all \" + L(iwSearchLinkInventory(LINK_SET, 7, \"\", -2)));"),
        ("before_a", "llSay(0, \"before_a \" + L(iwSearchLinkInventory(2, 7, \"\", -2)));"),
        ("before_b", "llSay(0, \"before_b \" + L(iwSearchLinkInventory(3, 7, \"\", -2)));"),
        // One link: only that prim gives up one of its two "card"s, and the
        // other prim keeps its own.
        (
            "remove_link_a",
            "iwRemoveLinkInventory(2, \"card\"); llSay(0, \"remove_link_a []\");"),
        ("after_a", "llSay(0, \"after_a \" + L(iwSearchLinkInventory(2, 7, \"\", -2)));"),
        ("after_b_untouched", "llSay(0, \"after_b_untouched \" + L(iwSearchLinkInventory(3, 7, \"\", -2)));"),
        // LINK_SET: every selected prim gives up its own copy, one per prim.
        (
            "remove_set",
            "iwRemoveLinkInventory(LINK_SET, \"card\"); llSay(0, \"remove_set []\");"),
        ("after_all", "llSay(0, \"after_all \" + L(iwSearchLinkInventory(LINK_SET, 7, \"\", -2)));"),
        ("after_b", "llSay(0, \"after_b \" + L(iwSearchLinkInventory(3, 7, \"\", -2)));"),
        // The root's own item is untouched by every removal above.
        ("root_own", "llSay(0, \"root_own \" + L(iwSearchInventory(7, \"\", -2)));"),
        // The second child still holds its second "card" after `remove_set`
        // took one per prim, so a second LINK_SET removal takes it and the list
        // after it shows the name gone at last: the rule is one per prim per
        // call, and not one per name ever.
        (
            "remove_set_again",
            "iwRemoveLinkInventory(LINK_SET, \"card\"); llSay(0, \"remove_set_again []\");"),
        ("after_set_again", "llSay(0, \"after_set_again \" + L(iwSearchLinkInventory(LINK_SET, 7, \"\", -2)));"),
        // A name no selected prim holds removes nothing.
        (
            "remove_missing",
            "iwRemoveLinkInventory(LINK_SET, \"Q558Nope\"); llSay(0, \"remove_missing []\");"),
        ("after_missing", "llSay(0, \"after_missing \" + L(iwSearchLinkInventory(LINK_SET, 7, \"\", -2)));"),
        // An absent link selects nothing and removes nothing.
        (
            "remove_absent_link",
            "iwRemoveLinkInventory(9, \"keep-a\"); llSay(0, \"remove_absent_link []\");"),
        ("after_absent_link", "llSay(0, \"after_absent_link \" + L(iwSearchLinkInventory(2, 7, \"\", -2)));"),
    };

    private static string SearchScript => IwBuild(SearchCases);

    private static string ChildScript => IwBuild(ChildCases);

    private static string LinksScript => IwBuild(LinksCases);

    // The remove section's script: the bodies are statements, not expressions.
    private static string RemoveScript
    {
        get
        {
            var sb = new StringBuilder();
            sb.Append(IwSListHelper);
            sb.Append("default\n{\n    state_entry()\n    {\n");
            foreach (var (name, body) in RemoveCases)
            {
                sb.Append("        ").Append(body).Append('\n');
            }
            sb.Append("    }\n}\n");
            return sb.ToString();
        }
    }

    private static string IwBuild((string Name, string Expr)[] cases)
    {
        var sb = new StringBuilder();
        sb.Append(IwSListHelper);
        sb.Append("default\n{\n    state_entry()\n    {\n");
        foreach (var (name, expr) in cases)
        {
            sb.Append("        llSay(0, \"").Append(name).Append(" \" + ").Append(expr).Append(");\n");
        }
        sb.Append("    }\n}\n");
        return sb.ToString();
    }

    // ── The runs ──────────────────────────────────────────────────────────────

    /// <summary>
    /// The four sections, each on its own harness.
    /// </summary>
    private static string RunIwSearch(string revision, bool yengine)
    {
        var sb = new StringBuilder();
        Line(sb, "pin " + revision);
        RunIwSearchSection(sb, yengine);
        RunIwChildSection(sb, yengine);
        RunIwLinksSection(sb, yengine);
        RunIwRemoveSection(sb, yengine);
        return sb.ToString();
    }

    private static void RunIwSearchSection(StringBuilder sb, bool yengine)
    {
        using var h = IwHarness(yengine);
        var set = IwParts(h);
        IwAddItem(set.Root, "1", IwSItem1, IwSAsset1, OpenMetaverse.AssetType.Notecard);
        IwAddItem(set.Root, "ab", IwSItem2, IwSAsset2, OpenMetaverse.AssetType.Notecard);
        IwAddItem(set.A, "_x", IwSItem3, IwSAsset3, OpenMetaverse.AssetType.Notecard);
        IwAddItem(set.A, "b", IwSItem4, IwSAsset4, OpenMetaverse.AssetType.Notecard);
        IwAddItem(set.B, "A", IwSItem5, IwSAsset5, OpenMetaverse.AssetType.Notecard);
        IwAddItem(set.B, "ba", IwSItem6, IwSAsset6, OpenMetaverse.AssetType.Notecard);
        IwAddItem(set.B, "tex", IwSItemTex, IwSAssetTex, OpenMetaverse.AssetType.Texture);
        IwLink(h, set);
        var script = SearchScript;
        var item = IwRez(h, set.Root, "search", script);
        // Two of the three refused types shout: 3 and 4 through LSLError, and 5
        // answers the empty list in silence.
        var (said, queue) = IwPump(h, item, "search", SearchCases.Length, 2);
        IwSection(sb, "search", h, script, said, queue);
    }

    private static void RunIwChildSection(StringBuilder sb, bool yengine)
    {
        using var h = IwHarness(yengine);
        var set = IwParts(h);
        IwAddItem(set.Root, "root-card", IwSItemRootCard, IwSAssetRootCard, OpenMetaverse.AssetType.Notecard);
        IwAddItem(set.A, "a-one", IwSItemAOne, IwSAssetAOne, OpenMetaverse.AssetType.Notecard);
        IwAddItem(set.A, "a-two", IwSItemATwo, IwSAssetATwo, OpenMetaverse.AssetType.Notecard);
        IwLink(h, set);
        var script = ChildScript;
        // The rez goes into the first child and not the root, which is the whole
        // of this section: the forward reads the host's own link number, and the
        // root is the one part where that number and LINK_ROOT are the same.
        var item = IwRez(h, set.A, "child", script);
        // Nothing shouts here: no refused type, no miss and no timeout.
        var (said, queue) = IwPump(h, item, "child", ChildCases.Length, 0);
        IwSection(sb, "child", h, script, said, queue);
    }

    private static void RunIwLinksSection(StringBuilder sb, bool yengine)
    {
        using var h = IwHarness(yengine);
        var set = IwParts(h);
        IwLink(h, set);
        var script = LinksScript;
        var item = IwRez(h, set.Root, "links", script);
        // Every refused type of both functions shouts, with its own wording: two
        // from iwSearchLinksByName and one from iwSearchLinksByDesc.
        var (said, queue) = IwPump(h, item, "links", LinksCases.Length, 3);
        IwSection(sb, "links", h, script, said, queue);
    }

    private static void RunIwRemoveSection(StringBuilder sb, bool yengine)
    {
        using var h = IwHarness(yengine);
        var set = IwParts(h);
        IwAddItem(set.Root, "keep-root", IwSKeepRoot, IwSKeepRootAsset, OpenMetaverse.AssetType.Notecard);
        IwAddItem(set.A, "card", IwSCardA, IwSCardAAsset, OpenMetaverse.AssetType.Notecard);
        // The second "card" on each child, at its own item and asset id: without
        // them no prim in the section holds two items of one name, and a handler
        // that removed every matching item from each selected prim would record
        // every line the pin records. The add cannot name one "card" — it
        // suffixes a duplicate (FindAvailableInventoryName 1011-1025) — so each
        // is added under a temporary name and renamed, the write that puts two
        // items of one name on one part (UpdateInventoryItem 1400-1464).
        IwAddItem(set.A, "card-tmp-a", IwSCardA2, IwSCardA2Asset, OpenMetaverse.AssetType.Notecard);
        IwRenameItem(set.A, IwSCardA2, "card");
        IwAddItem(set.A, "keep-a", IwSKeepA, IwSKeepAAsset, OpenMetaverse.AssetType.Notecard);
        IwAddItem(set.B, "card", IwSCardB, IwSCardBAsset, OpenMetaverse.AssetType.Notecard);
        IwAddItem(set.B, "card-tmp-b", IwSCardB2, IwSCardB2Asset, OpenMetaverse.AssetType.Notecard);
        IwRenameItem(set.B, IwSCardB2, "card");
        IwAddItem(set.B, "keep-b", IwSKeepB, IwSKeepBAsset, OpenMetaverse.AssetType.Notecard);
        IwLink(h, set);
        var script = RemoveScript;
        var item = IwRez(h, set.Root, "remove", script);
        // The remove shouts nothing: a void inline call with no error path.
        var (said, queue) = IwPump(h, item, "remove", RemoveCases.Length, 0);
        IwSection(sb, "remove", h, script, said, queue);
    }

    /// <summary>
    /// The harness every section runs on: the empty <c>[Chat]</c> section every
    /// said-case harness in the tool adds beside the <c>ChatModule</c> that
    /// records each llSay (<c>Program.cs</c> 333), and the engine check the run
    /// requires. No <c>[InWorldz.Phlox]</c> section is added, so the chat
    /// throttle is left to the engine's own default and this set does not
    /// depend on which way it falls: the pin's own
    /// <c>ThePauseChangesNoTextChannelOrResult</c> (<c>ErrorPauseTests.cs</c>
    /// 263-274) proves the said text and the rendered result are the same with
    /// the 15 ms pause and without it, for all four of the refusals this set
    /// raises (180-181 and 209-210 in the paused table).
    /// </summary>
    private static SchedulerHarness IwHarness(bool yengine)
    {
        var h = new SchedulerHarness(cfg => cfg.AddConfig("Chat"), withYEngine: yengine);
        RequireEngines(h, yengine);
        SceneHelpers.SetupSceneModules(h.Scene, h.Config, new ChatModule());
        return h;
    }

    /// <summary>
    /// The section's three prims, each added as its own group and still
    /// separate: the items go in before <see cref="IwLink"/>, the way the Q432d
    /// set's child item does, so an add cannot land on the wrong part's
    /// inventory.
    /// </summary>
    private static IwLinkset IwParts(SchedulerHarness h)
    {
        var set = new IwLinkset();
        set.Root = IwPart(IwSRoot, IwSRootName, IwSRootDesc);
        set.A = IwPart(IwSChildA, IwSAName, IwSADesc);
        set.B = IwPart(IwSChildB, IwSBName, IwSBDesc);
        set.RootGroup = new SceneObjectGroup(set.Root);
        set.AGroup = new SceneObjectGroup(set.A);
        set.BGroup = new SceneObjectGroup(set.B);
        h.Scene.AddNewSceneObject(set.RootGroup, false);
        h.Scene.AddNewSceneObject(set.AGroup, false);
        h.Scene.AddNewSceneObject(set.BGroup, false);
        return set;
    }

    /// <summary>
    /// The link, run after the items are in: the root takes the two children,
    /// which numbers the root 1 and the children 2 and 3 in the order they were
    /// added (SceneObjectGroup.cs 4394-4398, 4416, 4434). OnRezScript resolves
    /// the script's host through the scene's own lookup (PhloxEngine.cs 807), so
    /// the run rezzes after this and checks the scene still resolves the child.
    /// </summary>
    private static void IwLink(SchedulerHarness h, IwLinkset set)
    {
        set.RootGroup.LinkToGroup(set.AGroup);
        set.RootGroup.LinkToGroup(set.BGroup);
        Require(h.Scene.GetSceneObjectPart(set.A.LocalId) != null,
            "the scene does not resolve the first child after linking");
        Require(h.Scene.GetSceneObjectPart(set.B.LocalId) != null,
            "the scene does not resolve the second child after linking");
    }

    private static SceneObjectPart IwPart(UUID uuid, string name, string description) =>
        new(Owner, PrimitiveBaseShape.Default, Vector3.Zero, Quaternion.Identity, Vector3.Zero)
        {
            Name = name,
            UUID = uuid,
            Description = description,
        };

    /// The inventory type that goes beside an asset type. The two enums carry
    /// the same numbers for the two types this set's items are, and the only
    /// one the searches read is the asset type (`kvp.Value.Type`,
    /// LSLSystemAPI.cs 5418); `RemoveInventoryItem`'s script test
    /// (SceneObjectPartInventory.cs 1496) compares the inventory type against
    /// LSL, which no item here is. Spelled out so neither number is a guess.
    private static int IwInvType(OpenMetaverse.AssetType type) =>
        type switch
        {
            OpenMetaverse.AssetType.Notecard => (int)OpenMetaverse.InventoryType.Notecard,
            OpenMetaverse.AssetType.Texture => (int)OpenMetaverse.InventoryType.Texture,
            _ => (int)type,
        };

    /// <summary>
    /// One item at the section's fixed ids and asset type, its creation date
    /// pinned and its description left at the item's default. The fields go on
    /// the item the inventory holds directly, the way the Q447 and Q432d sets
    /// do. Neither inventory write here is neutral. The add fires
    /// `TriggerScriptChangedEvent`, `Changed.ALLOWED_DROP` at `allowedDrop`
    /// true and `Changed.INVENTORY` at false (SceneObjectPartInventory.cs
    /// 1101-1104), and `UpdateInventoryItem` — which the remove section's
    /// rename below calls — fires the latter and restores a zeroed asset id
    /// from the item it replaces (1429-1430). No part holds a script when the
    /// items go in, the rez coming after the link, so neither write reaches a
    /// script and the recording carries no changed event.
    /// </summary>
    private static void IwAddItem(SceneObjectPart part, string name, UUID item, UUID asset, OpenMetaverse.AssetType type)
    {
        part.Inventory.AddInventoryItem(new TaskInventoryItem
        {
            Name = name,
            AssetID = asset,
            ItemID = item,
            Type = (int)type,
            InvType = IwInvType(type),
            CreationDate = IwSDate,
        }, true);
    }

    /// <summary>
    /// Renames an item the part already holds, the remove section's route to a
    /// part holding two items of one name. The add path will not give one: it
    /// runs the name through `FindAvailableInventoryName`
    /// (SceneObjectPartInventory.cs 1011-1025), which suffixes a name the part
    /// holds ("card 1"), while `UpdateInventoryItem` (1400-1464) stores the
    /// name it is given with no collision check — the write a viewer's rename
    /// takes, and the one that leaves the dictionary holding two entries of a
    /// name, which is the shape `iwRemoveLinkInventory`'s `break` after the
    /// first hit (6050-6058) exists for. The item is fetched, renamed and
    /// written back the way the Q447 and Q432d sets mutate an item they added
    /// (Inventory.cs 429-431), its asset id carried so the update's zero-asset
    /// restore (1429-1430) has nothing to restore, and the read-back is
    /// required so a rename that did not take fails the run before the
    /// recording is written. The event it fires reaches no script: no part
    /// holds one at this point, the rez coming after the link.
    /// </summary>
    private static void IwRenameItem(SceneObjectPart part, UUID item, string name)
    {
        var stored = part.Inventory.GetInventoryItem(item);
        Require(stored != null, $"the item {item} is not in the part's inventory before the rename");
        stored.Name = name;
        part.Inventory.UpdateInventoryItem(stored);
        Require(part.Inventory.GetInventoryItem(item)?.Name == name,
            $"the item {item} did not take the name '{name}'");
    }

    /// <summary>
    /// The section's rez: the compiler's own verdict first (a script that does
    /// not compile never reaches an interpreter, and the loader drops the load to
    /// the engine's log, which the run cannot see), then the part's liveness the
    /// rez resolves its host through, then the script itself.
    /// </summary>
    private static UUID IwRez(SchedulerHarness h, SceneObjectPart part, string section, string script)
    {
        var compiler = PhloxCompiler.Compile(script);
        Require(!compiler.HasErrors(), $"the {section} script does not compile: {compiler.Report}");
        Require(h.Scene.GetSceneObjectPart(part.LocalId) != null,
            "the scene does not resolve the part before the rez");
        UUID item = h.RezScriptInto(part, script);
        Require(part.Inventory.GetInventoryItem(item) != null,
            "the script item is not in the part's inventory after the rez");
        return item;
    }

    /// <summary>
    /// One section's pump: until every case said and the script waits, then a
    /// fixed window so a line that comes later is recorded too. The run holds
    /// every say on channel 0 or the debug channel, the channel-0 count is the
    /// case count, and the debug count is what the section's refusals shout — a
    /// say on any other channel, a missing case say or a shout that did not fire
    /// fails the run before the recording is written.
    /// </summary>
    private static (List<(int Channel, string Message)> Said, int Queue) IwPump(
        SchedulerHarness h, UUID item, string section, int caseCount, int expectedDebug)
    {
        var tap = new EventTap(h, item);
        if (!tap.PumpUntil(
                () => h.SaidOn.Count(s => s.Channel == 0) >= caseCount && h.RunStateOf(item) == "Waiting",
                Cap))
        {
            throw new InvalidOperationException($"the {section} script did not say every case: " + h.Diagnose(item));
        }

        tap.PumpFor(TimeSpan.FromMilliseconds(500));
        if (h.RunStateOf(item) != "Waiting")
        {
            throw new InvalidOperationException($"the {section} script is " + h.RunStateOf(item));
        }

        foreach (var (channel, _) in h.SaidOn)
        {
            if (channel != 0 && channel != DebugChannel)
            {
                throw new InvalidOperationException("the " + section + " script said on channel " + channel);
            }
        }

        int said = h.SaidOn.Count(s => s.Channel == 0);
        if (said != caseCount)
        {
            throw new InvalidOperationException($"the {section} run said {said} channel-0 lines, not {caseCount}");
        }

        int debug = h.SaidOn.Count(s => s.Channel == DebugChannel);
        if (debug != expectedDebug)
        {
            throw new InvalidOperationException($"the {section} run shouted {debug} times, not {expectedDebug}");
        }

        return (h.SaidOn.ToList(), tap.Queue().Count);
    }

    /// <summary>
    /// One section's recording lines: the engine, the script's hash, every said
    /// line in the order the pin spoke them with its channel, and the queue the
    /// run left.
    /// </summary>
    private static void IwSection(
        StringBuilder sb, string name, SchedulerHarness h, string script,
        List<(int Channel, string Message)> said, int queue)
    {
        Line(sb, "section " + name);
        Line(sb, "engine " + h.Engine.Name);
        Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(script))));
        foreach (var (channel, message) in said)
        {
            Line(sb, "said " + channel + " " + Hex(Encoding.UTF8.GetBytes(message)));
        }

        Line(sb, "queue " + queue);
    }
}