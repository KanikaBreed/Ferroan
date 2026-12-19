// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// iwGetLinkInventoryPermMask (Q557, P4.G27.1, the link inventory getters):
// an integer, a text and an integer in and an integer answer — the permission
// word the selected prims have in common for the named item. The pin's body
// is `LSLSystemAPI.cs` 5993-6012 at Pin10
// 7dbaf74dd6d4c520d31875b7e37a31fade29323a, under its own summary at
// 5989-5992: `rc` starts at `-1`, every part `GetLinkParts` (7050-7080)
// selects contributes its *first* item of that name — the inner walk breaks
// on the match — and `rc &= (int)` of the word the mask index names (0 Base,
// 1 Current, 2 Group, 3 Everyone, 4 Next). So the answer is `-1` when no
// selected prim holds the item and the common bits when several do, a mask
// outside 0..4 contributing nothing to any prim, and each word crossing the
// pin's unchecked `(int)` cast, which wraps past 2^31 the way `as i32` does.
// That is the whole difference from `llGetInventoryPermMask` (5495-5516),
// which answers one prim's word: this one ANDs across the selection. The
// frame thread answers (D39): the handler in
// crates/ferroan-scene/src/frame.rs runs that rule.
//
// The entry lives on the `iw` table under the full name the patched compiler
// imports (D167's routing for the `iw*` names,
// `slua-patch/ossl-builtins.txt` 16) and under the cut name SLua scripts
// call, which `register_iw` writes by hand beside the pure entries — the
// convention Q375's four notecard readers follow. The id carries this
// item's block, 55702.
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_scene
// site in executor.cpp, where FerroanSceneArgs, pure_int, pure_string and
// scene_invoke sit above. build.rs scans this directory and generates the
// enum, the registration and the Rust dispatch from the marker below, so no
// shared file lists this binding, and a scene binding's row edits no shared
// Rust file for its answer: the answer is the frame's handler.

// ferroan-binding id=55702 name=GET_LINK_INVENTORY_PERM_MASK args=isi result=int lsl=iwGetLinkInventoryPermMask cfn=iw_get_link_inventory_perm_mask tables=iw scene=read

int iw_get_link_inventory_perm_mask(lua_State *L) {
    FerroanSceneArgs args{};
    args.ints[0] = pure_int(L, 1);
    size_t item_len = 0;
    args.text[0] = pure_string(L, 2, &item_len);
    args.text_len[0] = item_len;
    args.text_count = 1;
    args.ints[1] = pure_int(L, 3);
    args.int_count = 2;
    return scene_invoke(L, FERROAN_SCENE_GET_LINK_INVENTORY_PERM_MASK, args);
}