// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// iwGetLastOwner (Q557, P4.G27.1, the ninth of the row's getters and the
// only one that reads no inventory): no arguments and a key answer — the
// *prim's* last owner, not an item's. The pin's body is `LSLSystemAPI.cs`
// 5125 at Pin10 7dbaf74dd6d4c520d31875b7e37a31fade29323a, the whole of it:
// `return m_host.LastOwnerID.ToString();`. `SceneObjectPart.LastOwnerID`
// (SceneObjectPart.cs 1547-1556) is the part's own field, set to the owner
// when the part is built (486) and written by a transfer, so the answer is
// the stored part's last-owner id and not its owner's, its creator's or any
// item's. A null host has no part to read; the frame answers the zero key for
// it the way every scene read answers a gone host, and the pin's `m_host.`
// would throw — the divergence the frame's other reads record rather than
// reproduce, since a script of a gone prim has no host to call from.
//
// Both layers the pin declares name the answer `key` — the grammar
// (`grammar/funcs.txt` 378) and the RawMethods table
// (`Types/Defaults.cs` 2646-2652, `VarType.Key`) — and the generated builtins
// keep it (`slua-patch/ossl-builtins.txt` 22), so the marker answers `key`
// and a recording casts it with `(string)`, the shape Q447's
// `llGetInventoryKey` recording already uses.
//
// The entry lives on the `iw` table under the full name the patched compiler
// imports (D167's routing for the `iw*` names) and under the cut name SLua
// scripts call, which `register_iw` writes by hand beside the pure entries —
// the convention Q375's four notecard readers follow. The id carries this
// item's block, 55704.
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_scene
// site in executor.cpp, where FerroanSceneArgs and scene_invoke sit above.
// build.rs scans this directory and generates the enum, the registration
// and the Rust dispatch from the marker below, so no shared file lists this
// binding, and a scene binding's row edits no shared Rust file for its
// answer: the answer is the frame's handler.

// ferroan-binding id=55704 name=GET_LAST_OWNER args= result=key lsl=iwGetLastOwner cfn=iw_get_last_owner tables=iw scene=read

int iw_get_last_owner(lua_State *L) {
    FerroanSceneArgs args{};
    return scene_invoke(L, FERROAN_SCENE_GET_LAST_OWNER, args);
}