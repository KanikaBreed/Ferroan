// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// llSetLinkAlpha (Q499, the P4.G12.5 Colour and alpha row): a link number, a
// float alpha and a face, no answer. The pin's body is the loop over
// `GetLinkParts(linknumber)` calling `SetAlpha(part, alpha, face)` for each
// (LSLSystemAPI.cs 9628-9632 at Pin10 7dbaf74dd6). `GetLinkParts` (7050-7080)
// is the one link-number resolver: a null host selects nothing, LINK_SET takes
// every part in link order, LINK_ALL_OTHERS every part but the script's own,
// LINK_ALL_CHILDREN every part but the root, LINK_THIS the script's own part,
// 0 and LINK_ROOT the root, and a positive number the part whose LinkNum it
// is while it is at most the group's prim count — so a number past the count
// selects nothing and changes nothing. The frame thread answers and applies
// this call (D39); the handler in crates/ferroan-scene/src/frame.rs resolves
// the owner and the link number against the stored scene and runs each part's
// rule through that scene's own texture write.
//
// A fragment of the shim's one translation unit, not a standalone source: the
// generated ferroan_bindings.inc includes it at the register_pure and
// register_scene site in executor.cpp, where FerroanSceneArgs, scene_float,
// pure_int, scene_invoke and the FERROAN_SCENE_* enum sit above. build.rs
// scans this directory and generates the enum, the registration and the Rust
// dispatch from the marker below, so no shared file lists this binding, and a
// scene binding's row edits no shared Rust file at all: the answer is the
// frame's handler.

// ferroan-binding id=49906 name=SET_LINK_ALPHA args=ifi result=void lsl=SetLinkAlpha cfn=ll_set_link_alpha tables=ll scene=write

int ll_set_link_alpha(lua_State *L) {
    FerroanSceneArgs args{};
    args.ints[0] = pure_int(L, 1);
    args.floats[0] = scene_float(L, 2);
    args.float_count = 1;
    args.ints[1] = pure_int(L, 3);
    args.int_count = 2;
    return scene_invoke(L, FERROAN_SCENE_SET_LINK_ALPHA, args);
}
