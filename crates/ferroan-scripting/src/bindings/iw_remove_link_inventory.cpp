// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// iwRemoveLinkInventory (Q558, P4.G27.2 Inventory and link search, and link
// inventory remove): a link number and an item name, no answer. The pin's
// body is `LSLSystemAPI.cs` 6043-6063 at Pin10
// 7dbaf74dd6d4c520d31875b7e37a31fade29323a — for every part
// `GetLinkParts(linknumber)` selects (7050-7080), the first item whose `Name`
// is the argument under the inventory's read lock, and that one item's id
// through `part.Inventory.RemoveInventoryItem` once the lock is let go, the
// comment at 6060 carrying Halcyon's one-removal-per-prim rule
// (LSLSystemAPI.cs:5498-5503). A selection holding no prim runs nothing, and a
// name no selected prim holds runs nothing.
//
// The frame thread applies this call (D39), the handler in
// crates/ferroan-scene/src/frame.rs running the pin's walk over the stored
// parts and `StoredScene::remove_task_items` per part that holds the name —
// the removal the region's buy worker and a script rez already take
// (crates/ferroan-scene/src/stored_scene.rs 5773). The pin's further removal
// effects have no Ferroan counterpart and are recorded in docs/found/Q558.md:
// the `PrimFlags.Scripted` reclaim when the last script leaves
// (SceneObjectPartInventory.cs 1487), `InvalidateDeepEffectivePerms` (1489)
// and `TriggerRemoveScript` for an LSL item (1496-1497).
//
// The entry lives on the `iw` table under the full name the patched LSL
// compiler imports (D167: every `iw*` call comes from `iw` under its full
// name, and `slua-patch/ossl-builtins.txt` 23 declares this one), which the
// generated `register_scene(L, "iw")` fills and `register_iw` carries the cut
// name an SLua script calls beside it, Q375's four notecard readers' convention;
// `register_ossl` runs after both and keeps a name a row has bound, so the
// placeholder this name answered before Q558 is replaced. The id carries Q558's block, 55800.
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_scene site in
// executor.cpp, where FerroanSceneArgs, pure_int, pure_string and
// scene_invoke sit above. build.rs scans this directory and generates the
// enum, the registration and the Rust dispatch from the marker below, so no
// shared file lists this binding, and a scene binding's row edits no shared
// Rust file for its answer: the answer is the frame's handler.

// ferroan-binding id=55800 name=REMOVE_LINK_INVENTORY args=is result=void lsl=iwRemoveLinkInventory cfn=iw_remove_link_inventory tables=iw scene=write

int iw_remove_link_inventory(lua_State *L) {
    FerroanSceneArgs args{};
    args.ints[0] = pure_int(L, 1);
    args.int_count = 1;
    size_t name_len = 0;
    args.text[0] = pure_string(L, 2, &name_len);
    args.text_len[0] = name_len;
    args.text_count = 1;
    return scene_invoke(L, FERROAN_SCENE_REMOVE_LINK_INVENTORY, args);
}