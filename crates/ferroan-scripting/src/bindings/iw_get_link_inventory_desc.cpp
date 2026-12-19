// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// iwGetLinkInventoryDesc (Q557, P4.G27.1, the link inventory getters): an
// integer and a text in and a text answer — the description of the first
// item whose name matches over every part the link number selects. The pin's
// body is `LSLSystemAPI.cs` 6258-6265 at Pin10
// 7dbaf74dd6d4c520d31875b7e37a31fade29323a: `GetLinkParts` (7050-7080)
// yields the parts, each inventory walked under a read lock, and the first
// `kvp.Value.Name == name` answering `kvp.Value.Description`; a selection
// with no match answers `string.Empty` and says nothing. That last clause is
// the whole difference from `llGetInventoryDesc` (5472-5480), whose miss runs
// `ShoutError` and whose null host answers the empty text with no shout: this
// read never shouts, so a recording that carries its miss pins the silence
// beside the answer. The frame thread answers (D39): the handler in
// crates/ferroan-scene/src/frame.rs runs that rule over the stored items,
// whose description row is never null, so the stored text is the pin's own.
//
// The entry lives on the `iw` table under the full name the patched compiler
// imports (D167's routing for the `iw*` names,
// `slua-patch/ossl-builtins.txt` 32) and under the cut name SLua scripts
// call, which `register_iw` writes by hand beside the pure entries — the
// convention Q375's four notecard readers follow. The id carries this
// item's block, 55705.
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_scene
// site in executor.cpp, where FerroanSceneArgs, pure_int, pure_string and
// scene_invoke sit above. build.rs scans this directory and generates the
// enum, the registration and the Rust dispatch from the marker below, so no
// shared file lists this binding, and a scene binding's row edits no shared
// Rust file for its answer: the answer is the frame's handler.

// ferroan-binding id=55705 name=GET_LINK_INVENTORY_DESC args=is result=text lsl=iwGetLinkInventoryDesc cfn=iw_get_link_inventory_desc tables=iw scene=read

int iw_get_link_inventory_desc(lua_State *L) {
    FerroanSceneArgs args{};
    args.ints[0] = pure_int(L, 1);
    size_t name_len = 0;
    args.text[0] = pure_string(L, 2, &name_len);
    args.text_len[0] = name_len;
    args.text_count = 1;
    args.int_count = 1;
    return scene_invoke(L, FERROAN_SCENE_GET_LINK_INVENTORY_DESC, args);
}