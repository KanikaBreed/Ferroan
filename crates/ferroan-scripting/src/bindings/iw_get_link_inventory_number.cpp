// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// iwGetLinkInventoryNumber (Q557, P4.G27.1, the link inventory getters):
// two integers in and an integer answer — the count of the task-inventory
// items the link number selects whose asset type is the second argument,
// every item of every selected prim for `-1` (`INVENTORY_ALL`, the same
// value as `INVENTORY_NONE`). The pin's body is `LSLSystemAPI.cs`
// 5972-5979 at Pin10 7dbaf74dd6d4c520d31875b7e37a31fade29323a: every part
// `GetLinkParts` (7050-7080) selects, each under a read lock, counting
// `type == -1 || kvp.Value.Type == type`. The count is over the whole
// selection and not over its first prim, and a selection holding no prim
// counts nothing. The frame thread answers (D39): the handler in
// crates/ferroan-scene/src/frame.rs walks the selected parts' stored items
// under that rule.
//
// The entry lives on the `iw` table under the full name the patched compiler
// imports (D167's routing for the `iw*` names,
// `slua-patch/ossl-builtins.txt` 14) and under the cut name SLua scripts
// call, which `register_iw` writes by hand beside the pure entries — the
// convention Q375's four notecard readers follow, the tie in
// tests/bindings_generated.rs reading both shapes. The id carries this
// item's block, 55700.
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_scene
// site in executor.cpp, where FerroanSceneArgs, pure_int and scene_invoke
// sit above. build.rs scans this directory and generates the enum, the
// registration and the Rust dispatch from the marker below, so no shared
// file lists this binding, and a scene binding's row edits no shared Rust
// file for its answer: the answer is the frame's handler.

// ferroan-binding id=55700 name=GET_LINK_INVENTORY_NUMBER args=ii result=int lsl=iwGetLinkInventoryNumber cfn=iw_get_link_inventory_number tables=iw scene=read

int iw_get_link_inventory_number(lua_State *L) {
    FerroanSceneArgs args{};
    args.ints[0] = pure_int(L, 1);
    args.ints[1] = pure_int(L, 2);
    args.int_count = 2;
    return scene_invoke(L, FERROAN_SCENE_GET_LINK_INVENTORY_NUMBER, args);
}