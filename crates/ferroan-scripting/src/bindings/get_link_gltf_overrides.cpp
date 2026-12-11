// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// llGetLinkGLTFOverrides (Q505, the G12.8 GLTF and render materials row's
// read): a link and a face, a list answer. The pin's body is
// `LSLSystemAPI.cs` 22356-22407 at Pin10 7dbaf74dd6: it reads the first
// link part whose overrides list is present — a part whose list is null is
// skipped and the walk goes on (22363-22364), the "only first matching link
// part" comment meaning the first part that matches, and `Put` nulls a
// list when its last entry leaves (GltfMaterialOverride.cs 375) — parses
// that part's stored override data as the compact LLSD text and answers
// one readable key and its value per stored member — the keys renamed (bc
// to base_color, mf to metallic_factor and the rest), the values as OSD's
// own text — or "raw" and the text when the data does not parse. The frame
// thread answers this call (D39): the handler in
// crates/ferroan-scene/src/frame.rs runs that rule against the stored
// part.
//
// The list answer is the flat block the Rust encoder builds under the
// scene list charging (D181); the shim's push copies it and the block is
// freed after the push, as every scene answer's is.
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_pure and
// register_scene site in executor.cpp, where FerroanSceneArgs, pure_int,
// scene_invoke and the FERROAN_SCENE_* enum sit above. build.rs scans this
// directory and generates the enum, the registration and the Rust dispatch
// from the marker below, so no shared file lists this binding, and a scene
// binding's row edits no shared Rust file at all: the answer is the frame's
// handler.

// ferroan-binding id=50507 name=GET_LINK_GLTF_OVERRIDES args=ii result=list lsl=GetLinkGLTFOverrides cfn=ll_get_link_gltf_overrides tables=ll scene=read

int ll_get_link_gltf_overrides(lua_State *L) {
    FerroanSceneArgs args{};
    args.ints[0] = pure_int(L, 1);
    args.ints[1] = pure_int(L, 2);
    args.int_count = 2;
    return scene_invoke(L, FERROAN_SCENE_GET_LINK_GLTF_OVERRIDES, args);
}