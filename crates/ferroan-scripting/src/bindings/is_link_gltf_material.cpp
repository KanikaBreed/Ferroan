// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// llIsLinkGLTFMaterial (Q505, the G12.8 GLTF and render materials row's
// read): a link and a face, an integer answer. The pin's body is
// `LSLSystemAPI.cs` 19782-19802 at Pin10 7dbaf74dd6: TRUE when the face has
// a glTF render material; ALL_SIDES only when every face has one; FALSE for
// a face or link that does not exist, and for a link that names several
// prims (LINK_SET, LINK_ALL_OTHERS, LINK_ALL_CHILDREN). It reads the
// face's render material entry (GltfMaterialOverride.GetRenderMaterial),
// not the GLTF override data. The frame thread answers this call (D39):
// the handler in crates/ferroan-scene/src/frame.rs resolves the link
// against the stored linkset and runs that rule.
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_pure and
// register_scene site in executor.cpp, where FerroanSceneArgs, pure_int,
// scene_invoke and the FERROAN_SCENE_* enum sit above. build.rs scans this
// directory and generates the enum, the registration and the Rust dispatch
// from the marker below, so no shared file lists this binding, and a scene
// binding's row edits no shared Rust file at all: the answer is the frame's
// handler.

// ferroan-binding id=50502 name=IS_LINK_GLTF_MATERIAL args=ii result=int lsl=IsLinkGLTFMaterial cfn=ll_is_link_gltf_material tables=ll scene=read

int ll_is_link_gltf_material(lua_State *L) {
    FerroanSceneArgs args{};
    args.ints[0] = pure_int(L, 1);
    args.ints[1] = pure_int(L, 2);
    args.int_count = 2;
    return scene_invoke(L, FERROAN_SCENE_IS_LINK_GLTF_MATERIAL, args);
}