// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// iwSearchLinksByDesc (Q558, P4.G27.2 Inventory and link search, and link
// inventory remove): a pattern, a match type and a links-only flag, a list
// answer. The pin's body is `LSLSystemAPI.cs` 18512-18531 at Pin10
// 7dbaf74dd6d4c520d31875b7e37a31fade29323a and it is
// [`iwSearchLinksByName`](iw_search_links_by_name.cpp) with two fields changed:
// the searched text is `part.Description` instead of `part.Name` (18524), and
// the refused match type shouts "IW_MATCH_COUNT/REGEX not valid for
// iwSearchLinksByDesc" (18514-18518) — the two texts are each other's only
// difference, so a handler that carried one name's wording into the other
// records a line the pin does not speak. Everything else is the same: every
// part of `m_host.ParentGroup` in `LinkNum` order, the `LinkNum` contributed
// when the pattern is empty or `iwMatchString(part.Description, pattern,
// matchType) == 1` (15636-15654), and the `Description` beside it when
// `linksOnly == 0`.
//
// The frame thread answers this call (D39): the handler in
// crates/ferroan-scene/src/frame.rs walks the stored group's parts in link
// order and the pattern match is Q347's own body —
// `ferroan_scripting::iw_match_string`, the port of `IwMatchStringCore`
// (15656-15673). The refused type rides Q432d's `SceneAnswer::ValueDelayed`
// shout.
//
// The entry lives on the `iw` table under the full name the patched LSL
// compiler imports (D167, `slua-patch/ossl-builtins.txt` 135), which the
// generated `register_scene(L, "iw")` fills and `register_iw` carries the cut
// name an SLua script calls beside it, Q375's four notecard readers' convention;
// `register_ossl` runs after both and keeps a bound name, so the placeholder
// this name answered before Q558 is replaced. The id carries Q558's block, 55804.
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_scene site in
// executor.cpp, where FerroanSceneArgs, pure_int, pure_string and
// scene_invoke sit above. build.rs scans this directory and generates the
// enum, the registration and the Rust dispatch from the marker below, so no
// shared file lists this binding, and a scene binding's row edits no shared
// Rust file for its answer: the answer is the frame's handler.

// ferroan-binding id=55804 name=SEARCH_LINKS_BY_DESC args=sii result=list lsl=iwSearchLinksByDesc cfn=iw_search_links_by_desc tables=iw scene=read

int iw_search_links_by_desc(lua_State *L) {
    FerroanSceneArgs args{};
    size_t pattern_len = 0;
    args.text[0] = pure_string(L, 1, &pattern_len);
    args.text_len[0] = pattern_len;
    args.text_count = 1;
    args.ints[0] = pure_int(L, 2);
    args.ints[1] = pure_int(L, 3);
    args.int_count = 2;
    return scene_invoke(L, FERROAN_SCENE_SEARCH_LINKS_BY_DESC, args);
}