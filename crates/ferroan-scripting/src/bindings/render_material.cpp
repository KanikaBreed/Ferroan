// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// llRenderMaterial (Q505, the G12.8 GLTF and render materials row's
// write): one text material, no answer. The pin's body is
// `LSLSystemAPI.cs` 20117-20120 at Pin10 7dbaf74dd6: it is
// llSetRenderMaterial(materialId, ALL_SIDES) — the material on every face,
// the same 200 ms sleep. The frame thread answers and applies this call
// (D39): the handler in crates/ferroan-scene/src/frame.rs runs the same
// rule llSetRenderMaterial runs, with the face fixed at ALL_SIDES.
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_pure and
// register_scene site in executor.cpp, where FerroanSceneArgs, pure_string,
// scene_invoke and the FERROAN_SCENE_* enum sit above. build.rs scans this
// directory and generates the enum, the registration and the Rust dispatch
// from the marker below, so no shared file lists this binding, and a scene
// binding's row edits no shared Rust file at all: the answer is the frame's
// handler.

// ferroan-binding id=50504 name=RENDER_MATERIAL args=s result=void lsl=RenderMaterial cfn=ll_render_material tables=ll scene=write

int ll_render_material(lua_State *L) {
    FerroanSceneArgs args{};
    size_t material_len = 0;
    args.text[0] = pure_string(L, 1, &material_len);
    args.text_len[0] = material_len;
    args.text_count = 1;
    return scene_invoke(L, FERROAN_SCENE_RENDER_MATERIAL, args);
}