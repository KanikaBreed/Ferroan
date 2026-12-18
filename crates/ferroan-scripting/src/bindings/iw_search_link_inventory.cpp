// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// iwSearchLinkInventory (Q558, P4.G27.2 Inventory and link search, and link
// inventory remove): a link number, an asset type, a pattern and a match
// type, a list answer. The pin's body is `LSLSystemAPI.cs` 5958-5971 at Pin10
// 7dbaf74dd6d4c520d31875b7e37a31fade29323a: a match type above 2 is refused
// before anything is read — 3 and 4 each through `LSLError` (277) with
// Halcyon's text, any type above 4 silently (the pin's own test records both,
// `LinkInventoryOrderTests.cs` 117-124) — and the answer is an empty list with
// the script going on; otherwise the names of `type` (-1 any) over every part
// `GetLinkParts(link)` selects (7050-7080), through `SortedInventoryNames`
// (5412-5425), each name kept when the pattern is empty or
// `iwMatchString(name, pattern, matchtype) == 1` (15636-15654) and the kept
// names sorted into Halcyon's LSL inventory order (`InvNameComparer`
// 5385-5409), the port Q447 shipped at
// crates/ferroan-scene/src/inventory_order.rs. `iwSearchInventory`
// (5954-5957) forwards here with the host's own link number.
//
// The frame thread answers this call (D39): the handler in
// crates/ferroan-scene/src/frame.rs runs that walk over the stored parts, and
// the pattern match is Q347's own body — `ferroan_scripting::iw_match_string`,
// the port of `IwMatchStringCore` (15656-15673) — reached across the crate
// boundary the way Q546's wall clock and Q537's notecard parser are, so the
// search and the `iwMatchString` call answer one behaviour and not two. A
// refused match type rides Q432d's `SceneAnswer::ValueDelayed` shout.
//
// The entry lives on the `iw` table under the full name the patched LSL
// compiler imports (D167, `slua-patch/ossl-builtins.txt` 123), which the
// generated `register_scene(L, "iw")` fills and `register_iw` carries the cut
// name an SLua script calls beside it, Q375's four notecard readers' convention;
// `register_ossl` runs after both and keeps a bound name, so the placeholder
// this name answered before Q558 is replaced. The id carries Q558's block, 55802.
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_scene site in
// executor.cpp, where FerroanSceneArgs, pure_int, pure_string and
// scene_invoke sit above. build.rs scans this directory and generates the
// enum, the registration and the Rust dispatch from the marker below, so no
// shared file lists this binding, and a scene binding's row edits no shared
// Rust file for its answer: the answer is the frame's handler.

// ferroan-binding id=55802 name=SEARCH_LINK_INVENTORY args=iisi result=list lsl=iwSearchLinkInventory cfn=iw_search_link_inventory tables=iw scene=read

int iw_search_link_inventory(lua_State *L) {
    FerroanSceneArgs args{};
    args.ints[0] = pure_int(L, 1);
    args.ints[1] = pure_int(L, 2);
    size_t pattern_len = 0;
    args.text[0] = pure_string(L, 3, &pattern_len);
    args.text_len[0] = pattern_len;
    args.text_count = 1;
    args.ints[2] = pure_int(L, 4);
    args.int_count = 3;
    return scene_invoke(L, FERROAN_SCENE_SEARCH_LINK_INVENTORY, args);
}