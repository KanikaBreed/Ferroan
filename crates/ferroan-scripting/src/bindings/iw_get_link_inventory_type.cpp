// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// iwGetLinkInventoryType (Q557, P4.G27.1, the link inventory getters): an
// integer and a text in and an integer answer — the asset type of the first
// item whose name matches over every part the link number selects, and `-1`
// when no selected prim holds it. The pin's body is `LSLSystemAPI.cs`
// 5981-5988 at Pin10 7dbaf74dd6d4c520d31875b7e37a31fade29323a: `GetLinkParts`
// (7050-7080) yields the parts, each inventory walked under a read lock and
// the first `kvp.Value.Name == name` answering `kvp.Value.Type` — the item's
// asset type, the field `llGetInventoryType` (5431-5438) answers over one
// prim and Q447 already ports. The name walk is ordinal and case-sensitive,
// as the pin's `==` is, and a part with no match lets the walk carry on to
// the next selected prim. The frame thread answers (D39): the handler in
// crates/ferroan-scene/src/frame.rs runs that rule over the stored items.
//
// The entry lives on the `iw` table under the full name the patched compiler
// imports (D167's routing for the `iw*` names,
// `slua-patch/ossl-builtins.txt` 15) and under the cut name SLua scripts
// call, which `register_iw` writes by hand beside the pure entries — the
// convention Q375's four notecard readers follow. The id carries this
// item's block, 55701.
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_scene
// site in executor.cpp, where FerroanSceneArgs, pure_int, pure_string and
// scene_invoke sit above. build.rs scans this directory and generates the
// enum, the registration and the Rust dispatch from the marker below, so no
// shared file lists this binding, and a scene binding's row edits no shared
// Rust file for its answer: the answer is the frame's handler.

// ferroan-binding id=55701 name=GET_LINK_INVENTORY_TYPE args=is result=int lsl=iwGetLinkInventoryType cfn=iw_get_link_inventory_type tables=iw scene=read

int iw_get_link_inventory_type(lua_State *L) {
    FerroanSceneArgs args{};
    args.ints[0] = pure_int(L, 1);
    size_t name_len = 0;
    args.text[0] = pure_string(L, 2, &name_len);
    args.text_len[0] = name_len;
    args.text_count = 1;
    args.int_count = 1;
    return scene_invoke(L, FERROAN_SCENE_GET_LINK_INVENTORY_TYPE, args);
}