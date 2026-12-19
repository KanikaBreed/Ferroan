// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// iwGetLinkInventoryName (Q557, P4.G27.1, the link inventory getters): three
// integers in and a text answer — the `number`th name of `type` (`-1` any)
// over every part the link number selects, in the LSL order. The pin's body
// is `LSLSystemAPI.cs` 6013-6015 at Pin10
// 7dbaf74dd6d4c520d31875b7e37a31fade29323a — its summary line and
// `InventoryNameAt(GetLinkParts(linknumber), type, number)` — over
// `SortedInventoryNames` (5411-5424), which gathers the names of every
// selected prim's task inventory under a read lock, keeps the `type == -1 ||
// Type == type` ones and sorts the whole collection with `InvNameComparer`
// (5385-5409, its `OrderLSL` at 5388: letters compared without case, space,
// punctuation and digits ordered by their place in that string and characters
// outside it sorting after), and `InventoryNameAt` (5426-5430), which answers
// `""` for an index outside `0..count`. One list comes out of the whole
// selection, not one per prim: a name in a child sorts among the root's. The
// frame thread answers (D39): the handler in
// crates/ferroan-scene/src/frame.rs runs that rule over the stored items with
// `inventory_order::lsl_name_order`, the port of the same comparer Q447's
// `llGetInventoryName` (5373-5377) already uses.
//
// The entry lives on the `iw` table under the full name the patched compiler
// imports (D167's routing for the `iw*` names,
// `slua-patch/ossl-builtins.txt` 17) and under the cut name SLua scripts
// call, which `register_iw` writes by hand beside the pure entries — the
// convention Q375's four notecard readers follow. The id carries this
// item's block, 55703.
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_scene
// site in executor.cpp, where FerroanSceneArgs, pure_int and scene_invoke
// sit above. build.rs scans this directory and generates the enum, the
// registration and the Rust dispatch from the marker below, so no shared
// file lists this binding, and a scene binding's row edits no shared Rust
// file for its answer: the answer is the frame's handler.

// ferroan-binding id=55703 name=GET_LINK_INVENTORY_NAME args=iii result=text lsl=iwGetLinkInventoryName cfn=iw_get_link_inventory_name tables=iw scene=read

int iw_get_link_inventory_name(lua_State *L) {
    FerroanSceneArgs args{};
    args.ints[0] = pure_int(L, 1);
    args.ints[1] = pure_int(L, 2);
    args.ints[2] = pure_int(L, 3);
    args.int_count = 3;
    return scene_invoke(L, FERROAN_SCENE_GET_LINK_INVENTORY_NAME, args);
}