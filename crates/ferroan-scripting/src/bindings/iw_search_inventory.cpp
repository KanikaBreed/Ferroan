// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// iwSearchInventory (Q558, P4.G27.2 Inventory and link search, and link
// inventory remove): an asset type, a pattern and a match type, a list
// answer. The pin's body is `LSLSystemAPI.cs` 5954-5957 at Pin10
// 7dbaf74dd6d4c520d31875b7e37a31fade29323a and its whole body is a forward:
// `iwSearchLinkInventory(m_host.LinkNum, type, pattern, matchtype)`, so the
// search is over the calling script's own prim and every rule below is the
// link search's. The frame thread answers this call (D39): the handler in
// crates/ferroan-scene/src/frame.rs selects the host part and runs
// `SortedInventoryNames` (5412-5425) over it — the item names of `type`, every
// item for -1 (`INVENTORY_ALL`), filtered by the pattern and sorted into the
// LSL order by Halcyon's `InvNameComparer` (5385-5409), the port Q447 shipped
// at crates/ferroan-scene/src/inventory_order.rs.
//
// A refused match type answers an empty list AND speaks, the script going on:
// 3 and 4 through `LSLError` (277) with Halcyon's two texts and any type above
// 4 silently (5962-5967). Q432d's `SceneAnswer::ValueDelayed` shout carries
// both halves — the answer that speaks before its value, the channel
// `iwGetLinkInventoryCreator` already rides.
//
// The entry lives on the `iw` table under the full name the patched LSL
// compiler imports (D167, `slua-patch/ossl-builtins.txt` 122), which the
// generated `register_scene(L, "iw")` fills and `register_iw` carries the cut
// name an SLua script calls beside it, Q375's four notecard readers' convention;
// `register_ossl` runs after both and keeps a bound name, so the placeholder
// this name answered before Q558 is replaced. The id carries Q558's block, 55801.
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_scene site in
// executor.cpp, where FerroanSceneArgs, pure_int, pure_string and
// scene_invoke sit above. build.rs scans this directory and generates the
// enum, the registration and the Rust dispatch from the marker below, so no
// shared file lists this binding, and a scene binding's row edits no shared
// Rust file for its answer: the answer is the frame's handler.

// ferroan-binding id=55801 name=SEARCH_INVENTORY args=isi result=list lsl=iwSearchInventory cfn=iw_search_inventory tables=iw scene=read

int iw_search_inventory(lua_State *L) {
    FerroanSceneArgs args{};
    args.ints[0] = pure_int(L, 1);
    args.ints[1] = pure_int(L, 3);
    args.int_count = 2;
    size_t pattern_len = 0;
    args.text[0] = pure_string(L, 2, &pattern_len);
    args.text_len[0] = pattern_len;
    args.text_count = 1;
    return scene_invoke(L, FERROAN_SCENE_SEARCH_INVENTORY, args);
}