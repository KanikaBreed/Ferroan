// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// iwSearchLinksByName (Q558, P4.G27.2 Inventory and link search, and link
// inventory remove): a pattern, a match type and a links-only flag, a list
// answer. The pin's body is `LSLSystemAPI.cs` 18492-18511 at Pin10
// 7dbaf74dd6d4c520d31875b7e37a31fade29323a: a match type above 2 is refused
// through `ScriptShoutError` (269-273 over `ShoutError` 658-663) with
// "IW_MATCH_COUNT/REGEX not valid for iwSearchLinksByName" and the answer is an
// empty list with the script going on; otherwise every part of
// `m_host.ParentGroup` in `LinkNum` order — the whole group, not a link
// selection, and with no type filter — contributes its `LinkNum` when the
// pattern is empty or `iwMatchString(part.Name, pattern, matchType) == 1`
// (15636-15654), and its `Name` beside it when `linksOnly == 0`. The answer is
// one list of the two interleaved, which is why its elements are integers and
// text and not one or the other.
//
// The frame thread answers this call (D39): the handler in
// crates/ferroan-scene/src/frame.rs walks the stored group's parts in link
// order and the pattern match is Q347's own body —
// `ferroan_scripting::iw_match_string`, the port of `IwMatchStringCore`
// (15656-15673) — so the search and the `iwMatchString` call answer one
// behaviour and not two. The refused type rides Q432d's
// `SceneAnswer::ValueDelayed` shout.
//
// The entry lives on the `iw` table under the full name the patched LSL
// compiler imports (D167, `slua-patch/ossl-builtins.txt` 134), which the
// generated `register_scene(L, "iw")` fills and `register_iw` carries the cut
// name an SLua script calls beside it, Q375's four notecard readers' convention;
// `register_ossl` runs after both and keeps a bound name, so the placeholder
// this name answered before Q558 is replaced. The id carries Q558's block, 55803.
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_scene site in
// executor.cpp, where FerroanSceneArgs, pure_int, pure_string and
// scene_invoke sit above. build.rs scans this directory and generates the
// enum, the registration and the Rust dispatch from the marker below, so no
// shared file lists this binding, and a scene binding's row edits no shared
// Rust file for its answer: the answer is the frame's handler.

// ferroan-binding id=55803 name=SEARCH_LINKS_BY_NAME args=sii result=list lsl=iwSearchLinksByName cfn=iw_search_links_by_name tables=iw scene=read

int iw_search_links_by_name(lua_State *L) {
    FerroanSceneArgs args{};
    size_t pattern_len = 0;
    args.text[0] = pure_string(L, 1, &pattern_len);
    args.text_len[0] = pattern_len;
    args.text_count = 1;
    args.ints[0] = pure_int(L, 2);
    args.ints[1] = pure_int(L, 3);
    args.int_count = 2;
    return scene_invoke(L, FERROAN_SCENE_SEARCH_LINKS_BY_NAME, args);
}