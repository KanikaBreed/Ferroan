// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// llSetColor (Q499, the P4.G12.5 Colour and alpha row): a vector colour and a
// face, no answer. The pin's body is `SetColor(m_host, color, face)`
// (LSLSystemAPI.cs 9480-9483 at Pin10 7dbaf74dd6); its helper at 7254-7263
// clamps each component into [0, 1] with `Math.Max` and `Math.Min`, hands the
// part `SetFaceColorAlpha(face, colour, null)` (SceneObjectPart.cs
// 3970-4025, which leaves a face's alpha alone while the alpha is null and
// does nothing for a face that is neither inside [0, sides) nor ALL_SIDES),
// and then calls `SendFullUpdateToAllClients`. The frame thread answers and
// applies this call (D39): the handler in crates/ferroan-scene/src/frame.rs
// runs those rules through the stored scene's own texture write, and the
// change reaches the viewers with the frame's next offer, in frame order.
//
// A fragment of the shim's one translation unit, not a standalone source: the
// generated ferroan_bindings.inc includes it at the register_pure and
// register_scene site in executor.cpp, where FerroanSceneArgs, scene_vector,
// pure_int, scene_invoke and the FERROAN_SCENE_* enum sit above. build.rs
// scans this directory and generates the enum, the registration and the Rust
// dispatch from the marker below, so no shared file lists this binding, and a
// scene binding's row edits no shared Rust file at all: the answer is the
// frame's handler.

// ferroan-binding id=49900 name=SET_COLOUR args=vi result=void lsl=SetColor cfn=ll_set_colour tables=ll scene=write

int ll_set_colour(lua_State *L) {
    FerroanSceneArgs args{};
    scene_vector(L, 1, args, 0);
    args.ints[0] = pure_int(L, 2);
    args.int_count = 1;
    return scene_invoke(L, FERROAN_SCENE_SET_COLOUR, args);
}
