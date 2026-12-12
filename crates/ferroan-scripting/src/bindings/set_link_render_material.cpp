// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// llSetLinkRenderMaterial (Q505, the G12.8 GLTF and render materials row's
// write): a link, a text material and a face, no answer. The pin's body is
// `LSLSystemAPI.cs` 21753-21763 at Pin10 7dbaf74dd6: llSetRenderMaterial on
// the link's prims (GetLinkParts), with the same 0.2 s delay. The frame
// thread answers and applies this call (D39): the handler in
// crates/ferroan-scene/src/frame.rs resolves the link against the stored
// linkset and runs SetPartRenderMaterial on each part it names.
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_pure and
// register_scene site in executor.cpp, where FerroanSceneArgs, pure_string,
// pure_int, scene_invoke and the FERROAN_SCENE_* enum sit above. build.rs
// scans this directory and generates the enum, the registration and the
// Rust dispatch from the marker below, so no shared file lists this
// binding, and a scene binding's row edits no shared Rust file at all: the
// answer is the frame's handler.

// ferroan-binding id=50506 name=SET_LINK_RENDER_MATERIAL args=isi result=void lsl=SetLinkRenderMaterial cfn=ll_set_link_render_material tables=ll scene=write

int ll_set_link_render_material(lua_State *L) {
    FerroanSceneArgs args{};
    args.ints[0] = pure_int(L, 1);
    args.int_count = 1;
    size_t material_len = 0;
    args.text[0] = pure_string(L, 2, &material_len);
    args.text_len[0] = material_len;
    args.text_count = 1;
    args.ints[1] = pure_int(L, 3);
    args.int_count = 2;
    return scene_invoke(L, FERROAN_SCENE_SET_LINK_RENDER_MATERIAL, args);
}