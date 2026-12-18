// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// llGetLinkNumberOfSides (Q499, the P4.G12.5 Colour and alpha row): a link
// number, an integer answer. The pin's body is at LSLSystemAPI.cs
// 9468-9476 (Pin10 7dbaf74dd6): a null host answers 0, and otherwise the
// answer is the sum of `GetNumberOfSides` over every part `GetLinkParts`
// selects (7050-7080) — the comment there is Halcyon's, "the sides of every
// prim the link number selects". A link number past the group's prim count
// selects nothing and so answers 0, which is the row's third oracle case.
// The frame thread answers this call (D39: it owns the scene state); the
// handler in crates/ferroan-scene/src/frame.rs resolves the owner and the
// link number against the stored scene and sums the counts.
//
// A fragment of the shim's one translation unit, not a standalone source: the
// generated ferroan_bindings.inc includes it at the register_pure and
// register_scene site in executor.cpp, where FerroanSceneArgs, pure_int,
// scene_invoke and the FERROAN_SCENE_* enum sit above. build.rs scans this
// directory and generates the enum, the registration and the Rust dispatch
// from the marker below, so no shared file lists this binding, and a scene
// binding's row edits no shared Rust file at all: the answer is the frame's
// handler.

// ferroan-binding id=49907 name=GET_LINK_NUMBER_OF_SIDES args=i result=int lsl=GetLinkNumberOfSides cfn=ll_get_link_number_of_sides tables=ll scene=read

int ll_get_link_number_of_sides(lua_State *L) {
    FerroanSceneArgs args{};
    args.ints[0] = pure_int(L, 1);
    args.int_count = 1;
    return scene_invoke(L, FERROAN_SCENE_GET_LINK_NUMBER_OF_SIDES, args);
}
