// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// llGetRenderMaterial (Q505, the G12.8 GLTF and render materials row's read):
// one integer face, a text answer. The pin's body is `LSLSystemAPI.cs`
// 19764-19771 at Pin10 7dbaf74dd6: ALL_SIDES reads face zero; a face that
// does not exist reads NULL_KEY; the face's render material reads as its
// inventory name, its key on a full-perm object, or NULL_KEY
// (RenderMaterialAsSeen, 19891-19895). The frame thread answers this call
// (D39: it owns the scene state): the handler in crates/ferroan-scene/src/
// frame.rs runs that rule against the stored part, and the pin's answer for
// the gone part is the frame's, not this file's.
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_pure and
// register_scene site in executor.cpp, where FerroanSceneArgs, pure_int,
// scene_invoke and the FERROAN_SCENE_* enum sit above. build.rs scans this
// directory and generates the enum, the registration and the Rust dispatch
// from the marker below, so no shared file lists this binding, and a scene
// binding's row edits no shared Rust file at all: the answer is the frame's
// handler.

// ferroan-binding id=50500 name=GET_RENDER_MATERIAL args=i result=text lsl=GetRenderMaterial cfn=ll_get_render_material tables=ll scene=read

int ll_get_render_material(lua_State *L) {
    FerroanSceneArgs args{};
    args.ints[0] = pure_int(L, 1);
    args.int_count = 1;
    return scene_invoke(L, FERROAN_SCENE_GET_RENDER_MATERIAL, args);
}