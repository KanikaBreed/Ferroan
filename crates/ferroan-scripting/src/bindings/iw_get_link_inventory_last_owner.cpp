// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// iwGetLinkInventoryLastOwner (Q557, P4.G27.1, the link inventory getters):
// an integer and a text in and a key answer — the last owner of the first
// item whose name matches over every part the link number selects. The pin's
// body is `LSLSystemAPI.cs` 6266-6273 at Pin10
// 7dbaf74dd6d4c520d31875b7e37a31fade29323a: `GetLinkParts` (7050-7080)
// yields the parts, each inventory walked under a read lock, and the first
// `kvp.Value.Name == name` answering `kvp.Value.LastOwnerID.ToString()`; a
// selection with no match answers `UUID.Zero` and says nothing, as the key
// read's miss does. The item's last owner is its own field
// (`TaskInventoryItem.cs`, `LastOwnerID`), written by a transfer and kept
// apart from the item's owner and from the prim's, which `iwGetLastOwner`
// (5125) answers instead. Both layers the pin declares name this `key` — the
// grammar and the RawMethods table (`Types/Defaults.cs` 2744-2750,
// `VarType.Key`) — and the generated builtins keep it
// (`slua-patch/ossl-builtins.txt` 33), so the marker answers `key` and a
// recording casts it with `(string)`, the shape Q447's `llGetInventoryKey`
// recording already uses. The frame thread answers (D39): the handler in
// crates/ferroan-scene/src/frame.rs runs that rule over the stored items.
//
// The entry lives on the `iw` table under the full name the patched compiler
// imports (D167's routing for the `iw*` names) and under the cut name SLua
// scripts call, which `register_iw` writes by hand beside the pure entries —
// the convention Q375's four notecard readers follow. The id carries this
// item's block, 55706.
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_scene
// site in executor.cpp, where FerroanSceneArgs, pure_int, pure_string and
// scene_invoke sit above. build.rs scans this directory and generates the
// enum, the registration and the Rust dispatch from the marker below, so no
// shared file lists this binding, and a scene binding's row edits no shared
// Rust file for its answer: the answer is the frame's handler.

// ferroan-binding id=55706 name=GET_LINK_INVENTORY_LAST_OWNER args=is result=key lsl=iwGetLinkInventoryLastOwner cfn=iw_get_link_inventory_last_owner tables=iw scene=read

int iw_get_link_inventory_last_owner(lua_State *L) {
    FerroanSceneArgs args{};
    args.ints[0] = pure_int(L, 1);
    size_t name_len = 0;
    args.text[0] = pure_string(L, 2, &name_len);
    args.text_len[0] = name_len;
    args.text_count = 1;
    args.int_count = 1;
    return scene_invoke(L, FERROAN_SCENE_GET_LINK_INVENTORY_LAST_OWNER, args);
}