// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// llBreakAllLinks (Q507, P4.G12.10): no arguments, no answer. The pin's body
// (LSLSystemAPI.cs 6957-6982 at Pin10 7dbaf74dd6) gates on the script's own
// item's PERMISSION_CHANGE_LINKS mask bit and its granter, then runs
// BreakAllLinksCore (6985-6999): every child of a group of two or more
// delinks, each leaving part and each round's still-held parts taking the
// LINK event. The frame thread answers and applies this call (D39: it owns
// the scene state): the handler in crates/ferroan-scene/src/frame.rs runs
// those rules through the stored scene's link plan, and the write reaches
// the viewers with the frame's next offer, in frame order.
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_pure and
// register_scene site in executor.cpp, where FerroanSceneArgs, scene_invoke
// and the FERROAN_SCENE_* enum sit above. build.rs scans this directory and
// generates the enum, the registration and the Rust dispatch from the marker
// below, so no shared file lists this binding, and a scene binding's row
// edits no shared Rust file at all: the answer is the frame's handler.

// ferroan-binding id=50702 name=BREAK_ALL_LINKS args= result=void lsl=BreakAllLinks cfn=ll_break_all_links tables=ll scene=write

int ll_break_all_links(lua_State *L) {
    FerroanSceneArgs args{};
    return scene_invoke(L, FERROAN_SCENE_BREAK_ALL_LINKS, args);
}