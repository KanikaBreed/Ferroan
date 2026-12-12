// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// llSetRenderMaterial (Q505, the G12.8 GLTF and render materials row's
// write): a text material and an integer face, no answer. The pin's body is
// `LSLSystemAPI.cs` 19773-19780 at Pin10 7dbaf74dd6: the material resolves
// from the prim's inventory or as a key (RenderMaterialKeyOrName,
// 19866-19878, NULL_KEY removing it), the face's overrides are cleared but
// their texture transforms are kept (SetPartRenderMaterial, 19883-19888,
// through GltfMaterialOverride.SetRenderMaterial), and the call sleeps
// 200 ms after it. The frame thread answers and applies this call (D39):
// the handler in crates/ferroan-scene/src/frame.rs runs those rules through
// the stored scene's own change path, and the write reaches the viewers
// with the frame's next offer, in frame order.
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_pure and
// register_scene site in executor.cpp, where FerroanSceneArgs, pure_string,
// pure_int, scene_invoke and the FERROAN_SCENE_* enum sit above. build.rs
// scans this directory and generates the enum, the registration and the
// Rust dispatch from the marker below, so no shared file lists this
// binding, and a scene binding's row edits no shared Rust file at all: the
// answer is the frame's handler.

// ferroan-binding id=50501 name=SET_RENDER_MATERIAL args=si result=void lsl=SetRenderMaterial cfn=ll_set_render_material tables=ll scene=write

int ll_set_render_material(lua_State *L) {
    FerroanSceneArgs args{};
    size_t material_len = 0;
    args.text[0] = pure_string(L, 1, &material_len);
    args.text_len[0] = material_len;
    args.text_count = 1;
    args.ints[0] = pure_int(L, 2);
    args.int_count = 1;
    return scene_invoke(L, FERROAN_SCENE_SET_RENDER_MATERIAL, args);
}