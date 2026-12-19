// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// llBreakLink (Q507, P4.G12.10): one int link number, no answer. The pin's
// body (LSLSystemAPI.cs 6880-6896 at Pin10 7dbaf74dd6) gates on the script's
// own item's PERMISSION_CHANGE_LINKS mask bit and runs BreakLinkCore
// (6899-6955): LINK_ROOT delinks every child and re-links the rest under
// the first of them, any other number delinks the one part it names, and
// each leaving part and the broken group's remaining parts take the LINK
// event. The frame thread answers and applies this call (D39: it owns the
// scene state): the handler in crates/ferroan-scene/src/frame.rs runs those
// rules through the stored scene's link plan, and the write reaches the
// viewers with the frame's next offer, in frame order.
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_pure and
// register_scene site in executor.cpp, where FerroanSceneArgs, pure_int,
// scene_invoke and the FERROAN_SCENE_* enum sit above. build.rs scans this
// directory and generates the enum, the registration and the Rust dispatch
// from the marker below, so no shared file lists this binding, and a scene
// binding's row edits no shared Rust file at all: the answer is the frame's
// handler.

// ferroan-binding id=50701 name=BREAK_LINK args=i result=void lsl=BreakLink cfn=ll_break_link tables=ll scene=write

int ll_break_link(lua_State *L) {
    FerroanSceneArgs args{};
    args.ints[0] = pure_int(L, 1);
    args.int_count = 1;
    return scene_invoke(L, FERROAN_SCENE_BREAK_LINK, args);
}