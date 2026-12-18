// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// llSetAlpha (Q499, the P4.G12.5 Colour and alpha row): a float alpha and a
// face, no answer. The pin's body is `SetAlpha(m_host, alpha, face)`
// (LSLSystemAPI.cs 9515-9518 at Pin10 7dbaf74dd6); its helper at 7266-7299
// clamps the alpha into [0, 1] with `Math.Max` and `Math.Min`, takes the part's
// texture entry (a null one becomes `new TextureEntry(UUID.Zero)`), and for a
// face inside [0, sides) creates that face, sets its alpha and updates the
// entry; for ALL_SIDES it creates and sets every face below the count and the
// default texture's, then updates the entry. A face outside both is nothing.
// Unlike llSetColor this body sends no full update of its own: the entry's
// dirty flags are what `UpdateTextureEntry` (SceneObjectPart.cs 5390-5413)
// schedules. The frame thread answers and applies this call (D39); the handler
// in crates/ferroan-scene/src/frame.rs runs those rules through the stored
// scene's own texture write.
//
// A fragment of the shim's one translation unit, not a standalone source: the
// generated ferroan_bindings.inc includes it at the register_pure and
// register_scene site in executor.cpp, where FerroanSceneArgs, scene_float,
// pure_int, scene_invoke and the FERROAN_SCENE_* enum sit above. build.rs
// scans this directory and generates the enum, the registration and the Rust
// dispatch from the marker below, so no shared file lists this binding, and a
// scene binding's row edits no shared Rust file at all: the answer is the
// frame's handler.

// ferroan-binding id=49902 name=SET_ALPHA args=fi result=void lsl=SetAlpha cfn=ll_set_alpha tables=ll scene=write

int ll_set_alpha(lua_State *L) {
    FerroanSceneArgs args{};
    args.floats[0] = scene_float(L, 1);
    args.float_count = 1;
    args.ints[0] = pure_int(L, 2);
    args.int_count = 1;
    return scene_invoke(L, FERROAN_SCENE_SET_ALPHA, args);
}
