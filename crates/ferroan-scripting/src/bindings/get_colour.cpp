// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// llGetColor (Q499, the P4.G12.5 Colour and alpha row): a face, a vector
// answer. The pin's body is `ColorOf(m_host, face)` (LSLSystemAPI.cs 9485 at
// Pin10 7dbaf74dd6), and `ColorOf` at 9488-9513 reads the part's texture
// entry: a null part or a null entry answers <0, 0, 0>, ALL_SIDES averages
// every face's RGB over the side count (and answers zero when the count is not
// positive), a face inside [0, sides) answers that face's RGB, and any other
// face answers zero. The frame thread answers this call (D39: it owns the
// scene state); the handler in crates/ferroan-scene/src/frame.rs resolves the
// owner against the stored scene and runs that rule.
//
// A fragment of the shim's one translation unit, not a standalone source: the
// generated ferroan_bindings.inc includes it at the register_pure and
// register_scene site in executor.cpp, where FerroanSceneArgs, pure_int,
// scene_invoke and the FERROAN_SCENE_* enum sit above. build.rs scans this
// directory and generates the enum, the registration and the Rust dispatch
// from the marker below, so no shared file lists this binding, and a scene
// binding's row edits no shared Rust file at all: the answer is the frame's
// handler.

// ferroan-binding id=49903 name=GET_COLOUR args=i result=vector lsl=GetColor cfn=ll_get_colour tables=ll scene=read

int ll_get_colour(lua_State *L) {
    FerroanSceneArgs args{};
    args.ints[0] = pure_int(L, 1);
    args.int_count = 1;
    return scene_invoke(L, FERROAN_SCENE_GET_COLOUR, args);
}
